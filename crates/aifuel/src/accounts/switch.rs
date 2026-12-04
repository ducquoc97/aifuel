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

pub(super) fn require_offline_confirmation(
    provider: Provider,
    offline_confirmed: bool,
) -> Result<(), String> {
    if provider == Provider::Claude && !offline_confirmed {
        return Err("stop Claude and all processes that can modify its login, then confirm with --offline-confirmed before switching; keep them stopped until the switch finishes".to_owned());
    }
    Ok(())
}

pub(super) fn switch_checked(
    store: &Store,
    provider: Provider,
    id: &str,
    expected_identity: Option<&str>,
    offline_confirmed: bool,
) -> Result<SwitchReport, String> {
    require_offline_confirmation(provider, offline_confirmed)?;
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
    })
}
