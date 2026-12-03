//! Ways an account enters the registry, and shared-item linking for profiles.

use super::fsutil::create_private_dir;
use super::spec::{Layout, Provider, Spec};
use super::store::{Account, AddOutcome, Store};
use std::path::Path;
use std::process::Command;

/// Register the provider's current default login.
pub fn snapshot_default(
    store: &Store,
    provider: Provider,
    id: Option<&str>,
) -> Result<(Account, AddOutcome), String> {
    let _lock = store.lock()?;
    let spec = provider.spec();
    let login = spec
        .read_login(&spec.default_layout(store.home()))
        .map_err(|error| format!("{error}; sign in with the {} CLI first", spec.name))?;
    store.add_login(provider, &login, id)
}

/// Register a Codex `auth.json` snapshot file. The file is only read.
pub fn import_file(
    store: &Store,
    provider: Provider,
    file: &Path,
    id: Option<&str>,
) -> Result<(Account, AddOutcome), String> {
    if provider != Provider::Codex {
        return Err("import supports codex auth.json files only".to_owned());
    }
    let _lock = store.lock()?;
    let spec = provider.spec();
    let login = spec.read_login(&Layout {
        credentials: file.to_path_buf(),
        identity: file.to_path_buf(),
    })?;
    store.add_login(provider, &login, id)
}

/// Sign a brand-new account in through the harness's own login flow, with the
/// harness pointed at a scratch profile, then register the result.
pub fn login_new(
    store: &Store,
    provider: Provider,
    id: Option<&str>,
) -> Result<(Account, AddOutcome), String> {
    let spec = provider.spec();
    let pending = store.profile_dir(provider, &format!(".pending-{}", std::process::id()));
    create_private_dir(&pending)?;
    let outcome = (|| {
        let (program, args) = spec
            .login_command
            .split_first()
            .expect("login command is never empty");
        let status = Command::new(program)
            .args(args)
            .env(spec.env_var, &pending)
            .status()
            .map_err(|error| format!("could not start {program}: {error}"))?;
        if !status.success() {
            return Err(format!(
                "{program} exited with {status}; nothing registered"
            ));
        }
        let login = spec
            .read_login(&spec.profile_layout(&pending))
            .map_err(|error| format!("{error}; the login did not complete"))?;
        let _lock = store.lock()?;
        store.add_login(provider, &login, id)
    })();
    let _ = std::fs::remove_dir_all(&pending);
    outcome
}

/// Symlink the default login's shared items into `profile` where absent, so
/// conversation history, settings and skills are common to every account.
pub fn link_shared(spec: &Spec, home: &Path, profile: &Path) -> Result<(), String> {
    let source_dir = spec.default_dir(home);
    for item in spec.shared_items {
        let source = source_dir.join(item);
        let link = profile.join(item);
        if link.symlink_metadata().is_ok() {
            continue;
        }
        if !source.exists() {
            // Create the directory items up front so the first conversation
            // lands in the shared location rather than in the profile.
            if is_directory_item(item) {
                create_private_dir(&source)?;
            } else {
                continue;
            }
        }
        symlink(&source, &link)?;
    }
    Ok(())
}

fn is_directory_item(item: &str) -> bool {
    !item.contains('.')
}

#[cfg(unix)]
fn symlink(source: &Path, link: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(source, link)
        .map_err(|error| format!("could not link {}: {error}", link.display()))
}

#[cfg(not(unix))]
fn symlink(_: &Path, _: &Path) -> Result<(), String> {
    Err("linking shared items is supported on Unix only".to_owned())
}
