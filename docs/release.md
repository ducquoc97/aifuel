# Release

Publish only from a merged commit on `main` that carries the new version in the workspace `Cargo.toml`.

1. Bump with `scripts/release.sh prepare <version>`, merge the PR, then run `scripts/release.sh tag <version> --push`. That pushes the tag `v<version>`. The Release workflow tests the workspace, builds five targets and publishes the GitHub Release. Wait for it to pass before publishing crates.
2. Build the dashboard and the crate so `crates/aifuel/ui-dist` is current: `pnpm -C ui install --frozen-lockfile && pnpm -C ui build && cargo build --release -p aifuel`.
3. Confirm the package ships the dashboard: `cargo package -p aifuel --list --locked --allow-dirty | grep -x ui-dist/index.html`. `ui-dist` is generated and gitignored but listed in `include`, so cargo reports it as uncommitted and refuses without `--allow-dirty`. `git status --porcelain` does not list ignored files, and `include` packages ignored files under `src/` and `tests/` too, so check them explicitly before publishing: `git status --porcelain` must print nothing and `git status --porcelain --ignored -- crates/aifuel` must show only `!! crates/aifuel/ui-dist/`. Delete any other ignored file it shows, such as a `__pycache__` directory, then check again.
4. Publish one crate at a time, in dependency order, and wait for each to appear in the index before the next: `aifuel-core`, `aifuel-app`, `aifuel-providers`, `aifuel-mcp`, `aifuel-runtime`, then `aifuel`. Use `cargo publish -p <crate> --locked`, and add `--allow-dirty` for `aifuel` only. Do not use `cargo publish --workspace`: it needs cargo 1.90 or newer, and the workspace supports 1.88.
5. In an empty directory, run `cargo install aifuel --locked --version <version> --root <temp>` and start `<temp>/bin/aifuel --help`.

A published version cannot be deleted. If a crate is broken, run `cargo yank --version <version> <crate>` for it and for every crate that depends on it. If a publish stops part way, fix the problem and publish the next patch version for all six crates, because the crates already uploaded keep the failed version.
