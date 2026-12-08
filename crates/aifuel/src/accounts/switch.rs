//! Switching the default login to another registered account.

use super::fsutil::write_private;
use super::spec::Provider;
use super::store::{Account, Active, Store};
use std::fs;

pub struct SwitchReport {
    pub target: Account,
    pub before: Active,
    /// The registered account that was active before, if any.
    pub previous: Option<Account>,
    pub already_active: bool,
    /// The default login was not a saved profile, so it was saved first.
    pub saved: Option<Account>,
    pub managed_followed: bool,
    pub managed_pending: bool,
}

/// Make `id` the provider's default login.
///
/// The outgoing login is first synced back into its own profile, because the
/// harness may have refreshed (rotated) its tokens while it was the default;
/// the profile must hold the latest grant or the account would be locked out.
pub fn switch(store: &Store, provider: Provider, id: &str) -> Result<SwitchReport, String> {
    switch_checked(store, provider, id, None, false)
}

/// Switch after the caller has stopped Claude and every other credential writer.
/// The caller must keep them stopped until this function returns.
pub fn switch_offline_confirmed(
    store: &Store,
    provider: Provider,
    id: &str,
) -> Result<SwitchReport, String> {
    switch_checked(store, provider, id, None, true)
}

/// Claude Code rotates its login in place, so a switch is safe only while no
/// Claude process runs. On Linux that is detected from `/proc`, so no flag is
/// needed; `--offline-confirmed` still overrides, and other platforms (no
/// detection) still require it.
pub(super) fn require_offline_confirmation(
    provider: Provider,
    offline_confirmed: bool,
) -> Result<(), String> {
    if provider != Provider::Claude || offline_confirmed {
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        let pids = running_claude(std::path::Path::new("/proc"))?;
        if pids.is_empty() {
            return Ok(());
        }
        let list: Vec<String> = pids.iter().map(u32::to_string).collect();
        return Err(format!(
            "Claude is running (pid {}); quit it and keep it stopped until the switch finishes. To skip this check, pass --offline-confirmed",
            list.join(", ")
        ));
    }
    #[cfg(not(target_os = "linux"))]
    Err("stop Claude and all processes that can modify its login, then confirm with --offline-confirmed before switching; keep them stopped until the switch finishes".to_owned())
}

/// PIDs under `proc_root` that run Claude Code. A process counts when its
/// command name, program path, or Node script is Claude's: native installs
/// are `claude`, Nix wraps it as `.claude-wrapped`, npm runs it under `node`.
/// Errors when the process list cannot be read, because then nothing is known.
#[cfg(target_os = "linux")]
pub(super) fn running_claude(proc_root: &std::path::Path) -> Result<Vec<u32>, String> {
    let entries = fs::read_dir(proc_root)
        .map_err(|error| format!("could not check for a running Claude ({error}); pass --offline-confirmed after stopping it"))?;
    let mut pids: Vec<u32> = entries
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            is_claude(&entry.path()).then_some(pid)
        })
        .collect();
    pids.sort_unstable();
    Ok(pids)
}

#[cfg(target_os = "linux")]
fn is_claude(process: &std::path::Path) -> bool {
    let name_is_claude = |name: &str| matches!(name, "claude" | ".claude-wrapped");
    if fs::read_to_string(process.join("comm")).is_ok_and(|comm| name_is_claude(comm.trim())) {
        return true;
    }
    let Ok(cmdline) = fs::read(process.join("cmdline")) else {
        return false;
    };
    let args: Vec<_> = cmdline
        .split(|byte| *byte == 0)
        .map(String::from_utf8_lossy)
        .collect();
    let base = |arg: &str| arg.rsplit('/').next().unwrap_or(arg).to_owned();
    // `claude`, or an npm launch such as `node /usr/local/bin/claude`.
    args.iter().take(2).any(|arg| name_is_claude(&base(arg)))
        || args
            .iter()
            .any(|arg| arg.contains("@anthropic-ai/claude-code") && arg.ends_with("cli.js"))
}

pub(super) fn switch_checked(
    store: &Store,
    provider: Provider,
    id: &str,
    expected_identity: Option<&str>,
    offline_confirmed: bool,
) -> Result<SwitchReport, String> {
    require_offline_confirmation(provider, offline_confirmed)?;
    #[cfg(target_os = "linux")]
    let _gate = if provider == Provider::Codex {
        Some(super::codex_daemon::switch_lock(store)?)
    } else {
        None
    };
    let account = store.find(provider, id)?;
    let id = account.id.as_str();
    #[cfg(target_os = "linux")]
    if provider == Provider::Codex {
        super::codex_daemon::preflight(store, id)?;
    }
    let mut report = match switch_locked(store, provider, id, expected_identity, None) {
        Ok(report) => report,
        Err(error) => {
            #[cfg(target_os = "linux")]
            if provider == Provider::Codex {
                super::codex_daemon::cancel_switch(store);
            }
            return Err(error);
        }
    };
    #[cfg(target_os = "linux")]
    if provider == Provider::Codex {
        match super::codex_daemon::follow_switch(store, id) {
            Ok(super::codex_daemon::Follow::Absent) => {}
            Ok(super::codex_daemon::Follow::Complete) => report.managed_followed = true,
            Ok(super::codex_daemon::Follow::Pending) => report.managed_pending = true,
            Err(error) => {
                if error.starts_with("managed Codex switch failed: ERROR")
                    && !error.contains("UNCERTAIN:")
                {
                    if let Some(previous) = &report.previous {
                        return match rollback_codex_locked(
                            store,
                            &report.target.identity,
                            &previous.id,
                            &previous.identity,
                        ) {
                            Ok(_) => Err(format!(
                                "{error}; default account restored to {}",
                                previous.id
                            )),
                            Err(restore) => Err(format!(
                                "{error}; could not restore the default account: {restore}"
                            )),
                        };
                    }
                }
                return Err(format!(
                    "default account changed, but {error}; inspect the managed daemon before retrying"
                ));
            }
        }
    }
    Ok(report)
}

/// The caller must hold the Codex switch lock and keep the daemon switch pending.
#[cfg(target_os = "linux")]
pub(super) fn rollback_codex_locked(
    store: &Store,
    failed_identity: &str,
    previous_id: &str,
    previous_identity: &str,
) -> Result<(), String> {
    switch_locked(
        store,
        Provider::Codex,
        previous_id,
        Some(previous_identity),
        Some(failed_identity),
    )
    .map(|_| ())
}

fn switch_locked(
    store: &Store,
    provider: Provider,
    id: &str,
    expected_identity: Option<&str>,
    expected_current_identity: Option<&str>,
) -> Result<SwitchReport, String> {
    let _lock = store.lock()?;
    let target = store.find(provider, id)?;
    if expected_identity.is_some_and(|identity| identity != target.identity) {
        return Err("the selected account changed; select it again".to_owned());
    }
    let spec = provider.spec();
    let layout = spec.default_layout(store.home());
    if provider == Provider::Claude {
        super::spec::recover_claude_write(&layout)?;
        super::spec::recover_claude_write(
            &spec.profile_layout(&store.profile_dir(provider, &target.id)),
        )?;
    }
    let target_login = store.read_profile(&target)?;
    if target_login.identity != target.identity {
        return Err(
            "the selected account's profile does not match its identity; nothing was changed"
                .to_owned(),
        );
    }
    let before = store.active_state(provider)?;

    let mut previous = None;
    let mut saved = None;
    let current = match spec.read_login(&layout) {
        Ok(login) => Some(login),
        Err(error) => match layout.credentials.try_exists() {
            Ok(false) => None,
            Ok(true)
                if provider == Provider::Copilot
                    && super::copilot::signed_out_config(&layout.credentials) =>
            {
                None
            }
            Ok(true) => {
                return Err(format!(
                    "could not safely read the current {} login: {error}; nothing was changed",
                    provider.as_str()
                ));
            }
            Err(check_error) => {
                return Err(format!(
                    "could not check current {} credentials: {check_error}; nothing was changed",
                    provider.as_str()
                ));
            }
        },
    };
    if expected_current_identity.is_some_and(|identity| {
        current
            .as_ref()
            .is_none_or(|login| login.identity != identity)
    }) {
        return Err("the default account changed; it was not restored".to_owned());
    }
    if let Some(current) = current {
        previous =
            store.load()?.accounts.into_iter().find(|account| {
                account.provider == provider && account.identity == current.identity
            });
        if previous.is_none() {
            // Never overwrite a login that exists nowhere else.
            let (account, _) = store.add_login(provider, &current, None).map_err(|error| {
                format!(
                    "could not save the current {} login ({}) before switching: {error}; nothing was changed",
                    provider.as_str(),
                    current.label
                )
            })?;
            saved = Some(account.clone());
            previous = Some(account);
        } else if let Some(account) = &previous {
            store.write_profile(account, &current)?;
            if account.id == target.id {
                return Ok(SwitchReport {
                    target,
                    before,
                    previous,
                    already_active: true,
                    saved,
                    managed_followed: false,
                    managed_pending: false,
                });
            }
        }
    }

    if layout.identity != layout.credentials && layout.identity.exists() {
        let name = layout
            .identity
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = fs::read(&layout.identity)
            .map_err(|error| format!("could not read {}: {error}", layout.identity.display()))?;
        write_private(&store.backup_dir().join(format!("{name}.bak")), &bytes)?;
    }
    spec.write_login(&layout, &target_login)?;
    Ok(SwitchReport {
        target,
        before,
        previous,
        already_active: false,
        saved,
        managed_followed: false,
        managed_pending: false,
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn setup() -> (Store, Account, Account, Account) {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "aifuel-rollback-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("home")).unwrap();
        let store = Store::new(root.join("home"), root.join("config"));
        let mut accounts = Vec::new();
        for id in ["previous", "failed", "newer"] {
            let claims = URL_SAFE_NO_PAD.encode(
                serde_json::json!({"sub": id, "email": format!("{id}@example.com")}).to_string(),
            );
            let auth = serde_json::json!({
                "auth_mode": "chatgpt",
                "tokens": {"id_token": format!("h.{claims}.s"), "access_token": id,
                           "refresh_token": "refresh", "account_id": id}
            });
            let file = root.join(format!("{id}.json"));
            fs::write(&file, auth.to_string()).unwrap();
            accounts.push(
                super::super::ops::import_file(&store, Provider::Codex, &file, Some(id))
                    .unwrap()
                    .0,
            );
        }
        let [previous, failed, newer]: [Account; 3] = accounts.try_into().ok().unwrap();
        (store, previous, failed, newer)
    }

    #[test]
    fn running_claude_finds_native_nix_and_npm_installs_only() {
        let proc = std::env::temp_dir().join(format!("aifuel-proc-{}", std::process::id()));
        let cases = [
            ("11", "claude\n", "claude\0"),
            ("12", "zsh\n", "zsh\0"),
            (
                "13",
                ".claude-wrapped\n",
                "/nix/store/x/bin/.claude-wrapped\0",
            ),
            (
                "14",
                "node\n",
                "node\0/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js\0",
            ),
            ("15", "node\n", "node\0server.js\0"),
            ("16", "node\n", "node\0/usr/local/bin/claude\0--resume\0"),
        ];
        for (pid, comm, cmdline) in cases {
            fs::create_dir_all(proc.join(pid)).unwrap();
            fs::write(proc.join(pid).join("comm"), comm).unwrap();
            fs::write(proc.join(pid).join("cmdline"), cmdline).unwrap();
        }
        fs::create_dir_all(proc.join("self")).unwrap();
        assert_eq!(running_claude(&proc).unwrap(), vec![11, 13, 14, 16]);
        // An unreadable process list is unknown, not "nothing running".
        assert!(running_claude(&proc.join("missing")).is_err());
        fs::remove_dir_all(&proc).unwrap();
    }

    #[test]
    fn rollback_rejects_changed_default() {
        let (store, previous, failed, newer) = setup();
        switch(&store, Provider::Codex, &newer.id).unwrap();
        let _gate = super::super::codex_daemon::switch_lock(&store).unwrap();
        assert!(
            rollback_codex_locked(&store, &failed.identity, &previous.id, &previous.identity)
                .is_err()
        );
        assert_eq!(store.active(Provider::Codex).unwrap().unwrap().id, newer.id);
    }

    #[test]
    fn rollback_rejects_changed_previous_identity() {
        let (store, previous, failed, newer) = setup();
        switch(&store, Provider::Codex, &failed.id).unwrap();
        let _gate = super::super::codex_daemon::switch_lock(&store).unwrap();
        assert!(
            rollback_codex_locked(&store, &failed.identity, &previous.id, &newer.identity).is_err()
        );
        assert_eq!(
            store.active(Provider::Codex).unwrap().unwrap().id,
            failed.id
        );
    }

    #[test]
    fn rollback_restores_previous_when_failed_target_is_still_default() {
        let (store, previous, failed, _) = setup();
        switch(&store, Provider::Codex, &failed.id).unwrap();
        let _gate = super::super::codex_daemon::switch_lock(&store).unwrap();
        rollback_codex_locked(&store, &failed.identity, &previous.id, &previous.identity).unwrap();
        assert_eq!(
            store.active(Provider::Codex).unwrap().unwrap().id,
            previous.id
        );
    }
}
