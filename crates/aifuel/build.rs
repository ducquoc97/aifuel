//! The dashboard embeds the Vite bundle from ui-dist (see dashboard/ui.rs).
//! In a workspace checkout this script builds ui/dist when it is missing,
//! copies it into ui-dist, and fails with
//! instructions when neither the bundle nor pnpm is available. When the
//! bundle exists it only warns if ui/src looks newer, so Rust-only
//! builds stay fast and never need Node.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

fn main() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ui = manifest.join("../../ui");
    let dist_index = ui.join("dist/index.html");
    let bundle = manifest.join("ui-dist");

    println!("cargo:rerun-if-changed=build.rs");

    // A published crate ships the bundle in ui-dist, which `cargo package`
    // includes, and always carries Cargo.toml.orig. Only a workspace checkout
    // builds and copies it. Checking for ../../ui alone is not enough: a vendored
    // crate can sit beside an unrelated ui directory, and this script must never
    // run pnpm in, or embed files from, a directory that is not this workspace's.
    let published = manifest.join("Cargo.toml.orig").exists();
    if published || !ui.join("package.json").exists() {
        println!("cargo:rerun-if-changed={}", bundle.display());
        if !bundle.join("index.html").exists() {
            panic!(
                "ui-dist/index.html is missing from this crate. Use a release that ships it, \
                 or build from a full checkout with `cd ui && pnpm install && pnpm build`."
            );
        }
        return;
    }

    for dir in ["src", "index.html", "package.json", "dist"] {
        println!("cargo:rerun-if-changed={}", ui.join(dir).display());
    }

    if dist_index.exists() {
        if let (Ok(src), Ok(dist)) = (newest_mtime(&ui.join("src")), modified(&dist_index)) {
            if src > dist {
                println!(
                    "cargo:warning=ui/src is newer than ui/dist - run `cd ui && pnpm build` to refresh the embedded dashboard"
                );
            }
        }
    } else if !restore_cached_dist(&ui) {
        let built = Command::new("pnpm")
            .args(["install", "--frozen-lockfile"])
            .current_dir(&ui)
            .status()
            .and_then(|_| Command::new("pnpm").args(["build"]).current_dir(&ui).status());
        match built {
            Ok(status) if status.success() && dist_index.exists() => store_cached_dist(&ui),
            _ => panic!(
                "ui/dist is missing and could not be built automatically. \
                 Install Node and pnpm, then run `cd ui && pnpm install && pnpm build`."
            ),
        }
    }

    sync_bundle(&ui.join("dist"), &bundle);
}

/// Where built bundles are shared between worktrees, keyed by a hash of the
/// UI inputs. `AIFUEL_BUILD_CACHE` overrides the default under the user cache dir.
fn cache_entry(ui: &Path) -> Option<PathBuf> {
    let root = std::env::var_os("AIFUEL_BUILD_CACHE")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cache")))
                .map(|cache| cache.join("aifuel-build"))
        })?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for name in ["src", "public", "index.html", "package.json", "pnpm-lock.yaml", "vite.config.ts", "tsconfig.json"] {
        hash_tree(&ui.join(name), name, &mut hasher);
    }
    Some(root.join("ui-dist").join(format!("{:016x}", std::hash::Hasher::finish(&hasher))))
}

fn hash_tree(path: &Path, name: &str, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    if path.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let child = format!("{name}/{}", entry.file_name().to_string_lossy());
            hash_tree(&entry.path(), &child, hasher);
        }
    } else if let Ok(bytes) = std::fs::read(path) {
        name.hash(hasher);
        bytes.hash(hasher);
    }
}

/// Copies a cached bundle into ui/dist; false when there is none.
fn restore_cached_dist(ui: &Path) -> bool {
    let Some(entry) = cache_entry(ui) else { return false };
    entry.join("index.html").exists() && copy_dir(&entry, &ui.join("dist")).is_ok()
}

/// Saves ui/dist to the cache. Written to a temp dir and renamed, so parallel
/// builds never see a half-written entry; a lost race just keeps the winner.
fn store_cached_dist(ui: &Path) {
    let Some(entry) = cache_entry(ui) else { return };
    let temp = entry.with_extension(format!("tmp{}", std::process::id()));
    if copy_dir(&ui.join("dist"), &temp).is_err() || std::fs::rename(&temp, &entry).is_err() {
        let _ = std::fs::remove_dir_all(&temp);
    }
}

/// Replaces the crate's copy of the built bundle with ui/dist.
fn sync_bundle(dist: &Path, bundle: &Path) {
    // Always replace the copy: comparing mtimes would keep a stale bundle when
    // ui/dist is restored from a cache or archive with older timestamps.
    if bundle.exists() {
        std::fs::remove_dir_all(bundle).expect("could not clear ui-dist");
    }
    copy_dir(dist, bundle).expect("could not copy ui/dist into ui-dist");
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn modified(path: &Path) -> std::io::Result<SystemTime> {
    path.metadata().and_then(|m| m.modified())
}

fn newest_mtime(dir: &Path) -> std::io::Result<SystemTime> {
    let mut newest = modified(dir)?;
    for entry in std::fs::read_dir(dir)? {
        let path: PathBuf = entry?.path();
        let mtime = if path.is_dir() { newest_mtime(&path)? } else { modified(&path)? };
        if mtime > newest {
            newest = mtime;
        }
    }
    Ok(newest)
}
