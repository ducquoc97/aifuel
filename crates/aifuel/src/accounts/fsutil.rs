//! Private-file helpers: account credentials are written atomically with
//! owner-only permissions, never in place.

use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;

pub(super) fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("{} is not valid JSON: {error}", path.display()))
}

pub(super) fn create_private_dir(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|error| format!("could not create {}: {error}", path.display()))
    }
    #[cfg(not(unix))]
    fs::create_dir_all(path)
        .map_err(|error| format!("could not create {}: {error}", path.display()))
}

/// Write `bytes` to `path` through a sibling temp file and a rename, so a
/// reader (the harness itself) never sees a half-written credential file.
pub(super) fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", path.display()))?;
    create_private_dir(parent)?;
    let name = path
        .file_name()
        .ok_or_else(|| format!("{} has no file name", path.display()))?
        .to_string_lossy();
    static TEMP_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let temp = parent.join(format!(".{name}.aifuel-{}-{}.tmp", std::process::id(), TEMP_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let mut created = false;
    let mut write = || -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        created = true;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    };
    write().map_err(|error| {
        if created {
            let _ = fs::remove_file(&temp);
        }
        format!("could not write {}: {error}", path.display())
    })
}

/// `pid` followed by all its live descendants, read from /proc.
pub(super) fn process_tree(pid: u32) -> Vec<u32> {
    let mut parents = Vec::new();
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(child) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if let Some((parent, state)) = parent_and_state(child)
            && state != 'Z'
        {
            parents.push((parent, child));
        }
    }
    let mut tree = vec![pid];
    let mut index = 0;
    while let Some(&current) = tree.get(index) {
        tree.extend(
            parents
                .iter()
                .filter(|(p, _)| *p == current)
                .map(|(_, c)| *c),
        );
        index += 1;
    }
    tree
}

/// Whether `pid` still runs (a zombie has already exited).
pub(super) fn is_running(pid: u32) -> bool {
    parent_and_state(pid).is_some_and(|(_, state)| state != 'Z')
}

fn parent_and_state(pid: u32) -> Option<(u32, char)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `pid (comm) state ppid ...`; comm may contain spaces.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    let state = fields.next()?.chars().next()?;
    Some((fields.next()?.parse().ok()?, state))
}
