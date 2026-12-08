#!/bin/sh
# Release helper. Two steps, both safe to repeat:
#
#   scripts/release.sh prepare X.Y.Z        bump the version in a new worktree,
#                                           push a branch and open the PR
#   scripts/release.sh tag X.Y.Z [--push]   after the PR is merged, create the
#                                           vX.Y.Z tag on origin/main; with
#                                           --push also push it, which starts
#                                           the Release workflow
#
# Nothing is pushed to main. The tag is pushed only with --push.
set -eu

usage() {
    echo "usage: scripts/release.sh prepare X.Y.Z | tag X.Y.Z [--push]" >&2
    exit 2
}

[ $# -ge 2 ] || usage
STEP=$1
VERSION=$2
PUSH=${3:-}
case "$VERSION" in
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) echo "error: version must look like 0.2.1, got $VERSION" >&2; exit 2 ;;
esac
TAG="v$VERSION"

COMMON=$(git rev-parse --git-common-dir)
CONTROL=$(CDPATH= cd -- "$(dirname -- "$COMMON")" && pwd -P)
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
# shellcheck disable=SC1091
. "$SCRIPT_DIR/cargo-env.sh"

git fetch -q origin

current_version() {
    git show origin/main:Cargo.toml | sed -n 's/^version = "\(.*\)"/\1/p' | head -n 1
}

case "$STEP" in
prepare)
    OLD=$(current_version)
    if [ "$OLD" = "$VERSION" ]; then
        echo "error: origin/main is already at $VERSION" >&2
        exit 1
    fi
    BRANCH="chore/release-$VERSION"
    DIR="$CONTROL/release-$VERSION"
    if [ -e "$DIR" ]; then
        echo "error: $DIR already exists" >&2
        exit 1
    fi
    git worktree add -b "$BRANCH" "$DIR" origin/main
    sed -i.bak "s/^version = \"$OLD\"/version = \"$VERSION\"/" "$DIR/Cargo.toml"
    rm -f "$DIR/Cargo.toml.bak"
    (cd "$DIR" && cargo update --workspace --offline -q && cargo metadata --locked --offline --format-version 1 >/dev/null)
    git -C "$DIR" add Cargo.toml Cargo.lock
    git -C "$DIR" commit -q -m "chore(release): $VERSION"
    git -C "$DIR" push -q -u origin "$BRANCH"
    BODY=$(printf 'Bump the workspace from %s to %s (Cargo.toml and Cargo.lock only).\n\nAfter merge run `scripts/release.sh tag %s --push`.\n' "$OLD" "$VERSION" "$VERSION")
    gh pr create --base main --head "$BRANCH" --title "chore(release): $VERSION" --body "$BODY"
    echo "Worktree: $DIR"
    ;;
tag)
    OLD=$(current_version)
    if [ "$OLD" != "$VERSION" ]; then
        echo "error: origin/main has version $OLD, not $VERSION; merge the release PR first" >&2
        exit 1
    fi
    if git rev-parse -q --verify "refs/tags/$TAG" >/dev/null || git ls-remote --exit-code --tags origin "$TAG" >/dev/null 2>&1; then
        echo "error: tag $TAG already exists" >&2
        exit 1
    fi
    SHA=$(git rev-parse origin/main)
    git tag -a "$TAG" -m "$TAG" "$SHA"
    echo "Created $TAG on $SHA"
    if [ "$PUSH" = "--push" ]; then
        git push origin "$TAG"
        echo "Pushed $TAG; the Release workflow is starting"
    else
        echo "Not pushed. To start the Release workflow: git push origin $TAG"
    fi
    ;;
*)
    usage
    ;;
esac
