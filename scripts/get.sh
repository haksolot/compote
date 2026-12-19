#!/bin/sh
# Install the latest prebuilt compote release for this machine.
#
#   curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | sh
#
# Downloads the archive for this architecture from the GitHub release, checks it against the
# release's SHA256SUMS, refuses it on any mismatch, and installs it like install.sh:
# $PREFIX/lib/compote, linked from $PREFIX/bin/compote. Nothing else on the system changes.
#
#   COMPOTE_VERSION=0.1.0   install this version instead of the latest
#   PREFIX=/opt/compote     install under this folder instead of ~/.local
#
# Everything runs inside main, called on the last line, so a download cut short runs nothing.
set -eu

RELEASES_URL="${COMPOTE_RELEASES_URL:-https://github.com/haksolot/compote/releases}"

if [ -t 1 ]; then
    bold() { printf '\033[1m%s\033[0m\n' "$*"; }
    ok()   { printf '  \033[32m✓\033[0m %s\n' "$*"; }
    warn() { printf '  \033[33m!\033[0m %s\n' "$*"; }
    fail() { printf '  \033[31m✗\033[0m %s\n' "$*" >&2; exit 1; }
else
    bold() { printf '%s\n' "$*"; }
    ok()   { printf '  ok: %s\n' "$*"; }
    warn() { printf '  warning: %s\n' "$*"; }
    fail() { printf '  error: %s\n' "$*" >&2; exit 1; }
fi

# The SHA-256 of a file, with whichever tool the system has.
sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d' ' -f1
    else
        fail "Neither sha256sum nor shasum found: compote's archive can't be checked."
    fi
}

# The tag of the latest release: GitHub redirects /releases/latest to /releases/tag/<tag>.
latest_tag() {
    url="$(curl -fsSL -o /dev/null -w '%{url_effective}' "$RELEASES_URL/latest")" \
        || fail "Could not reach $RELEASES_URL/latest."
    tag="${url##*/tag/}"
    [ -n "$tag" ] && [ "$tag" != "$url" ] || fail "Could not find the latest release at $RELEASES_URL."
    printf '%s\n' "$tag"
}

main() {
    PREFIX="${PREFIX:-$HOME/.local}"
    LIB_DIR="$PREFIX/lib/compote"
    BIN_DIR="$PREFIX/bin"

    [ "$(uname -s)" = "Linux" ] || fail "Prebuilt releases are for Linux only. See https://github.com/haksolot/compote/blob/main/docs/installation.md"
    command -v curl >/dev/null 2>&1 || fail "curl not found."
    command -v tar >/dev/null 2>&1 || fail "tar not found."

    machine="$(uname -m)"
    case "$machine" in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
        *) fail "No prebuilt release for $machine (only x86_64 and aarch64). Build from source: https://github.com/haksolot/compote/blob/main/docs/installation.md#from-source" ;;
    esac

    if [ -n "${COMPOTE_VERSION:-}" ]; then
        tag="v${COMPOTE_VERSION#v}"
    else
        tag="$(latest_tag)"
    fi
    version="${tag#v}"
    name="compote-$version-linux-$arch"
    base="$RELEASES_URL/download/$tag"

    bold "Installing compote $tag for Linux $arch"

    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
    trap 'exit 1' HUP INT TERM

    curl -fsSL -o "$work/SHA256SUMS" "$base/SHA256SUMS" \
        || fail "Could not download $base/SHA256SUMS: is $tag a compote release? See $RELEASES_URL"
    expected="$(awk -v file="$name.tar.gz" '$2 == file || $2 == "*" file { print $1; exit }' "$work/SHA256SUMS")"
    [ -n "$expected" ] || fail "SHA256SUMS of $tag lists no $name.tar.gz."

    curl -fL --progress-bar -o "$work/$name.tar.gz" "$base/$name.tar.gz" \
        || fail "Could not download $base/$name.tar.gz."
    actual="$(sha256_of "$work/$name.tar.gz")"
    [ "$actual" = "$expected" ] \
        || fail "Checksum mismatch for $name.tar.gz: SHA256SUMS says $expected, the download is $actual. Nothing was installed."
    ok "Checked $name.tar.gz against SHA256SUMS"

    mkdir -p "$work/unpacked"
    tar -xzf "$work/$name.tar.gz" -C "$work/unpacked" --strip-components=1
    [ -x "$work/unpacked/compote" ] || fail "The archive holds no compote binary."

    # Swap the new folder in whole, as install.sh does: never half of each version.
    mkdir -p "$PREFIX/lib" "$BIN_DIR"
    staged="$(mktemp -d "$PREFIX/lib/.compote-install.XXXXXX")"
    trap 'rm -rf "$work" "$staged"' EXIT
    cp -a "$work/unpacked/." "$staged/"
    rm -rf "$LIB_DIR"
    mv "$staged" "$LIB_DIR"
    ln -sfn "$LIB_DIR/compote" "$BIN_DIR/compote"
    ok "Installed $("$BIN_DIR/compote" --version) to $LIB_DIR"

    case ":$PATH:" in
        *":$BIN_DIR:"*) ;;
        *) warn "$BIN_DIR is not in your PATH. Add it to your shell profile, for example:"
           warn "  echo 'export PATH=\"$BIN_DIR:\$PATH\"' >> ~/.profile" ;;
    esac

    bold "Next steps"
    cat <<EOF
  compote needs Swift 6.4+ (https://swift.org/install/linux) to build your apps, and usbmuxd
  to reach your iPhone over USB. Then:

  1. Log in with your Apple ID:   compote auth
  2. Install the iOS SDK from Xcode.xip (https://developer.apple.com/download/all/?q=Xcode):
                                  compote sdk install ~/Downloads/Xcode_XX.X.xip
  3. Check your setup:            compote doctor
  4. Create and run an app:       compote new Hello && cd Hello && compote dev
EOF
}

main "$@"
