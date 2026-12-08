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
# Nothing is pushed to main. The tag is pushed only with --push. If a step
# stops part way, read the error and finish it by hand; do not blindly rerun.
set -eu

usage() {
    echo "usage: scripts/release.sh prepare X.Y.Z | tag X.Y.Z [--push]" >&2
    exit 2
}

[ $# -ge 2 ] && [ $# -le 3 ] || usage
STEP=$1
VERSION=$2
PUSH=${3:-}
if ! printf '%s' "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; then
    echo "error: version must look like 0.2.1, got $VERSION" >&2
    exit 2
fi
if [ -n "$PUSH" ] && [ "$PUSH" != "--push" ]; then
    usage
fi
TAG="v$VERSION"

COMMON=$(git rev-parse --git-common-dir)
CONTROL=$(CDPATH= cd -- "$(dirname -- "$COMMON")" && pwd -P)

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
    if ! grep -q "^version = \"$VERSION\"" "$DIR/Cargo.toml"; then
        echo "error: could not write version $VERSION into $DIR/Cargo.toml; the worktree is left for inspection" >&2
        exit 1
    fi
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
    if git rev-parse -q --verify "refs/tags/$TAG" >/dev/null; then
        echo "error: tag $TAG already exists locally" >&2
        exit 1
    fi
    set +e
    git ls-remote --exit-code --tags origin "refs/tags/$TAG" >/dev/null 2>&1
    REMOTE=$?
    set -e
    if [ "$REMOTE" -eq 0 ]; then
        echo "error: tag $TAG already exists on origin" >&2
        exit 1
    elif [ "$REMOTE" -ne 2 ]; then
        echo "error: could not check origin for $TAG (exit $REMOTE)" >&2
        exit 1
    fi
    SHA=$(git rev-parse origin/main)
    git tag -a "$TAG" -m "$TAG" "$SHA"
    echo "Created $TAG on $SHA"
    if [ "$PUSH" = "--push" ]; then
        git push origin "refs/tags/$TAG"
        echo "Pushed $TAG; the Release workflow is starting"
    else
        echo "Not pushed. To start the Release workflow: git push origin refs/tags/$TAG"
    fi
    ;;
*)
    usage
    ;;
esac
