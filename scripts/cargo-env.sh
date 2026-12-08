# Source this file (`. scripts/cargo-env.sh`) before cargo to share compiled
# crates between worktrees through sccache. It does nothing when sccache is
# not installed. Incremental builds are turned off because sccache cannot
# cache them.
if command -v sccache >/dev/null 2>&1 && [ -z "${RUSTC_WRAPPER+set}" ]; then
    export RUSTC_WRAPPER=sccache
    export SCCACHE_DIR="${SCCACHE_DIR:-$HOME/.cache/aifuel-sccache}"
    export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
fi
