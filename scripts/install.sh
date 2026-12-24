#!/usr/bin/env bash
# Build compote from source and install it for the current user, on Linux or macOS.
# On Windows, use scripts/install.ps1.
#
#   ./scripts/install.sh                          # build and install to ~/.local
#   PREFIX=/opt/compote ./scripts/install.sh
#   COMPOTE_UNINSTALL=1 ./scripts/install.sh      # remove it
#
# get.sh does the installing, as for a prebuilt release: $PREFIX/lib/compote, linked from
# $PREFIX/bin/compote.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
fail() { printf 'error: %s\n' "$*" >&2; exit 1; }

if [ -n "${COMPOTE_UNINSTALL:-}" ]; then
    exec sh "$REPO_ROOT/scripts/get.sh"
fi

case "$(uname -s)" in
    Linux | Darwin) ;;
    *) fail "This script is for Linux and macOS. On Windows, run scripts/install.ps1 in PowerShell." ;;
esac
command -v cargo >/dev/null || fail "Rust not found: install it from https://rustup.rs"
for tool in cmake c++; do
    command -v "$tool" >/dev/null || fail "$tool not found: the C libraries of compote's programs need cmake, a C++ compiler and libclang"
done

# The version compote prints: the tag of HEAD, else its commit, with -dirty for uncommitted
# changes to tracked files.
if git -C "$REPO_ROOT" rev-parse --git-dir >/dev/null 2>&1; then
    version="$(git -C "$REPO_ROOT" describe --tags --exact-match --match 'v[0-9]*' HEAD 2>/dev/null)" \
        || version="commit $(git -C "$REPO_ROOT" rev-parse HEAD)"
    [ -z "$(git -C "$REPO_ROOT" status --porcelain --untracked-files=no)" ] || version="$version-dirty"
    export COMPOTE_BUILD_VERSION="$version"
fi

echo "Building compote (release). The first build takes several minutes."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/rust/target}"
cargo build --manifest-path "$REPO_ROOT/rust/Cargo.toml" -p compote -p compote-device -p compote-adi --release --locked \
    || fail "The build failed. It needs a C++ compiler, cmake and libclang (on Debian and Ubuntu: g++ cmake libclang-dev)."

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
cp "$CARGO_TARGET_DIR/release/"compote{,-device,-adi} "$REPO_ROOT/LICENSE" "$stage/"
cp "$REPO_ROOT/rust/crates/compote-adi/COPYING" "$stage/COMPOTE-ADI-LICENSE.txt"
COMPOTE_FROM="$stage" sh "$REPO_ROOT/scripts/get.sh"
