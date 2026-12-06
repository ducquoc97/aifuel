# Release

Publish only from a merged commit on `main` that carries the new version in the workspace `Cargo.toml`.

1. Push the tag `v<version>`. The Release workflow tests the workspace, builds five targets and publishes the GitHub Release. Wait for it to pass before publishing crates.
2. Build the dashboard and the crate so `crates/aifuel/ui-dist` is current: `pnpm -C ui install --frozen-lockfile && pnpm -C ui build && cargo build --release -p aifuel`.
3. Confirm the package ships the dashboard: `cargo package -p aifuel --list --locked | grep -x ui-dist/index.html`.
4. Publish the crates in dependency order and wait for each to appear in the index: `aifuel-core`, `aifuel-app`, `aifuel-providers`, then `aifuel-mcp` and `aifuel-runtime`, then `aifuel`. `cargo publish --workspace --locked` orders them and verifies all of them before it uploads any.
5. In an empty directory, run `cargo install aifuel --locked --version <version> --root <temp>` and start `<temp>/bin/aifuel --help`.

A published version cannot be deleted. If it is broken, run `cargo yank --version <version> <crate>` for every crate in it, fix the problem and publish the next patch version.
