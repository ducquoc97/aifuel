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
    } else {
        let built = Command::new("pnpm")
            .args(["install", "--frozen-lockfile"])
            .current_dir(&ui)
            .status()
            .and_then(|_| Command::new("pnpm").args(["build"]).current_dir(&ui).status());
        match built {
            Ok(status) if status.success() && dist_index.exists() => {}
            _ => panic!(
                "ui/dist is missing and could not be built automatically. \
                 Install Node and pnpm, then run `cd ui && pnpm install && pnpm build`."
            ),
        }
    }

    sync_bundle(&ui.join("dist"), &bundle);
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
