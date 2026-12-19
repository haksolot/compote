#!/usr/bin/env bash
# Build compote from source and install it for the current user.
#
#   ./scripts/install.sh              # build and install to ~/.local
#   PREFIX=/opt/compote ./scripts/install.sh
#
# Installs compote, compote-device and the resource bundles to $PREFIX/lib/compote and links
# $PREFIX/bin/compote to it. The bundles must stay next to the binary.
set -euo pipefail

PREFIX="${PREFIX:-$HOME/.local}"
LIB_DIR="$PREFIX/lib/compote"
BIN_DIR="$PREFIX/bin"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SWIFT_DIR="$REPO_ROOT/swift"
MIN_SWIFT="6.4"

bold() { printf '\033[1m%s\033[0m\n' "$*"; }
ok()   { printf '  \033[32m✓\033[0m %s\n' "$*"; }
warn() { printf '  \033[33m!\033[0m %s\n' "$*"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$*" >&2; exit 1; }

version_ge() { [ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -1)" = "$2" ]; }

bold "Checking prerequisites"

[ "$(uname -s)" = "Linux" ] || fail "This script supports Linux only."

command -v swift >/dev/null || fail "Swift not found. Install Swift $MIN_SWIFT+ from https://swift.org/install/linux"
swift_version="$(swift --version 2>&1 | sed -nE 's/.*Swift version ([0-9]+\.[0-9]+(\.[0-9]+)?).*/\1/p' | head -1)"
[ -n "$swift_version" ] || fail "Could not read the Swift version."
version_ge "$swift_version" "$MIN_SWIFT" || fail "Swift $swift_version found, $MIN_SWIFT+ required."
ok "Swift $swift_version"

command -v cargo >/dev/null || fail "Rust not found. compote-device (app launch, crash reports) is written in Rust: install it from https://rustup.rs"
ok "$(cargo --version)"

if command -v usbmuxd >/dev/null; then
    ok "usbmuxd installed"
    if command -v systemctl >/dev/null && ! systemctl is-active --quiet usbmuxd 2>/dev/null; then
        warn "usbmuxd is not running yet. It starts automatically when an iPhone is plugged in."
    fi
else
    warn "usbmuxd not found: compote needs it to talk to the iPhone over USB."
    if command -v pacman >/dev/null; then warn "  Install it with: sudo pacman -S usbmuxd"
    elif command -v apt-get >/dev/null; then warn "  Install it with: sudo apt-get install usbmuxd"
    elif command -v dnf >/dev/null; then warn "  Install it with: sudo dnf install usbmuxd"
    fi
fi

# The version compote prints, as Package.swift would compute it from git: the tag of HEAD,
# else its commit, with -dirty for uncommitted changes to tracked files. SwiftPM caches the
# evaluated Package.swift by its contents and the environment, not by the git state, so
# letting it read git itself can print whatever commit was checked out when that cache
# entry was made. Passing the version in the environment changes the cache key with it.
git_version() {
    git -C "$REPO_ROOT" rev-parse --git-dir >/dev/null 2>&1 || return 1
    local version
    version="$(git -C "$REPO_ROOT" describe --tags --exact-match HEAD 2>/dev/null)" \
        || version="commit $(git -C "$REPO_ROOT" rev-parse HEAD)"
    [ -z "$(git -C "$REPO_ROOT" status --porcelain --untracked-files=no)" ] || version="$version-dirty"
    printf '%s\n' "$version"
}

# Fails unless `$1 --version` prints the version in $2.
check_version() {
    local printed
    printed="$("$1" --version)"
    [ "$printed" = "compote $2" ] \
        || fail "$1 --version printed '$printed' instead of 'compote $2'. Run 'swift package --package-path $SWIFT_DIR purge-cache' and try again."
}

if version="$(git_version)"; then
    export XTOOL_VERSION="$version"
fi

bold "Building compote (release). The first build takes 10-20 minutes."
swift build --package-path "$SWIFT_DIR" --product compote -c release
bin_path="$(swift build --package-path "$SWIFT_DIR" --product compote -c release --show-bin-path)"
[ -x "$bin_path/compote" ] || fail "Build finished but $bin_path/compote is missing."
[ -z "${XTOOL_VERSION:-}" ] || check_version "$bin_path/compote" "$XTOOL_VERSION"
ok "Built $bin_path/compote"

bold "Building compote-device (release)"
cargo build --manifest-path "$REPO_ROOT/rust/Cargo.toml" -p compote-device --release --locked
device_helper="$REPO_ROOT/rust/target/release/compote-device"
[ -x "$device_helper" ] || fail "Build finished but $device_helper is missing."
ok "Built $device_helper"

bold "Installing to $LIB_DIR"
mkdir -p "$LIB_DIR" "$BIN_DIR"
tmp_dir="$(mktemp -d "$PREFIX/lib/.compote-install.XXXXXX")"
trap 'rm -rf "$tmp_dir"' EXIT
cp -a "$bin_path/compote" "$device_helper" "$tmp_dir/"
shopt -s nullglob
bundles=("$bin_path"/*.bundle "$bin_path"/*.resources)
shopt -u nullglob
[ ${#bundles[@]} -gt 0 ] || fail "No resource bundles found next to the binary."
cp -a "${bundles[@]}" "$tmp_dir/"
rm -rf "$LIB_DIR"
mv "$tmp_dir" "$LIB_DIR"
trap - EXIT
ln -sfn "$LIB_DIR/compote" "$BIN_DIR/compote"
ok "Installed $("$BIN_DIR/compote" --version)"

case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) warn "$BIN_DIR is not in your PATH. Add it to your shell profile." ;;
esac

bold "Next steps"
cat <<EOF
  1. Log in with your Apple ID:   compote auth
  2. Install the iOS SDK from Xcode.xip (https://developer.apple.com/download/all/?q=Xcode):
                                  compote sdk install ~/Downloads/Xcode_XX.X.xip
  3. Create and run an app:       compote new Hello && cd Hello && compote dev
EOF
