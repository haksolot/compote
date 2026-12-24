#!/bin/sh
# Install the latest prebuilt compote release on Linux or on a Mac with Apple silicon, for the
# current user.
#
#   curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | sh
#
# Downloads the archive for this processor from the GitHub release, checks it against the
# release's SHA256SUMS, refuses it on any mismatch, and installs it to $PREFIX/lib/compote, linked
# from $PREFIX/bin/compote. An upgrade replaces that folder whole. Nothing else on the system
# changes, and your login, SDK and paired devices (~/.config/compote) stay as they are.
#
#   COMPOTE_VERSION=0.2.0   install this version instead of the latest
#   PREFIX=/opt/compote     install under this folder instead of ~/.local
#   COMPOTE_UNINSTALL=1     remove compote instead
#   COMPOTE_FROM=<folder>   install the programs of this folder, downloading nothing (install.sh)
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
        sha256sum <"$1" | cut -d' ' -f1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 <"$1" | cut -d' ' -f1
    else
        fail "Neither sha256sum nor shasum found: compote's archive can't be checked."
    fi
}

# The tag of the latest release: GitHub redirects /releases/latest to /releases/tag/<tag>.
latest_tag() {
    url="$(curl -fsSL -o /dev/null -w '%{url_effective}' "$RELEASES_URL/latest")" \
        || fail "Could not reach $RELEASES_URL/latest."
    tag="${url##*/tag/}"
    # The repository also publishes the linker and the macro server that compote downloads.
    case "$tag" in
        v[0-9]*) printf '%s\n' "$tag" ;;
        *) fail "Could not find the latest compote at $RELEASES_URL. Choose a version there, and set COMPOTE_VERSION to it." ;;
    esac
}

# Whether the folder $1 is an installed compote, and not something of the user's.
is_compote() { [ -f "$1/compote" ] && [ -f "$1/compote-device" ]; }

uninstall() {
    if [ ! -e "$LIB_DIR" ] && [ ! -L "$BIN_DIR/compote" ]; then
        fail "compote is not installed in $PREFIX."
    fi
    if [ -e "$LIB_DIR" ]; then
        is_compote "$LIB_DIR" || fail "$LIB_DIR doesn't look like compote: nothing was removed."
        rm -rf "$LIB_DIR"
    fi
    if [ -L "$BIN_DIR/compote" ] && [ "$(readlink "$BIN_DIR/compote")" = "$LIB_DIR/compote" ]; then
        rm -f "$BIN_DIR/compote"
    fi
    ok "Removed compote from $PREFIX"
    config="${XDG_CONFIG_HOME:-$HOME/.config}/compote"
    cache="${XDG_CACHE_HOME:-$HOME/.cache}/compote"
    [ "$(uname -s)" != Darwin ] || cache="$HOME/Library/Caches/sh.compote"
    echo "  Your login, SDK and paired devices are still in $config, and downloads in $cache."
    echo "  Delete both folders if you don't want them any more."
}

# Installs the programs of the folder $1.
install_folder() {
    is_compote "$1" || fail "$1 holds no compote: nothing was installed."
    # Before the installed one goes: a compote that doesn't start here replaces nothing.
    printed="$("$1/compote" --version)" || fail "This compote doesn't start on this system. Nothing was installed."

    # Swap the new folder in whole: never half of each version, nor a file of the former one.
    mkdir -p "$PREFIX/lib" "$BIN_DIR"
    staged="$(mktemp -d "$PREFIX/lib/.compote-install.XXXXXX")"
    trap 'rm -rf ${work:+"$work"} "$staged"' EXIT
    cp -R "$1/." "$staged/"
    chmod 755 "$staged"
    rm -rf "$LIB_DIR"
    mv "$staged" "$LIB_DIR"
    ln -sfn "$LIB_DIR/compote" "$BIN_DIR/compote"
    ok "Installed $printed to $LIB_DIR"

    case ":$PATH:" in
        *":$BIN_DIR:"*) ;;
        *) profile='~/.profile'
           [ "$(uname -s)" != Darwin ] || profile='~/.zprofile'
           warn "$BIN_DIR is not in your PATH. Add it to your shell profile, for example:"
           warn "  echo 'export PATH=\"$BIN_DIR:\$PATH\"' >> $profile" ;;
    esac

    found="$(command -v compote || true)"
    if [ -n "$found" ] && [ "$found" != "$BIN_DIR/compote" ]; then
        warn "The command compote is still another one: $found"
    fi

    bold "Next steps"
    cat <<EOT
  1. Download Xcode.xip in a browser, from https://developer.apple.com/download/all/?q=Xcode
  2. Set compote up:              compote setup
     It installs Swift, lets you use an iPhone over USB, logs in with your Apple ID and
     installs the iOS SDK from Xcode.xip.
  3. Check your setup:            compote doctor
  4. Create and run an app:       compote new Hello && cd Hello && compote dev

  If you had compote 0.1.0: your SDK is kept, but log in again with compote auth login.
EOT
}

main() {
    PREFIX="${PREFIX:-$HOME/.local}"
    LIB_DIR="$PREFIX/lib/compote"
    BIN_DIR="$PREFIX/bin"

    if [ -n "${COMPOTE_UNINSTALL:-}" ]; then
        uninstall
        return
    fi
    # Never delete what isn't ours to make room.
    if [ -e "$LIB_DIR" ] && ! is_compote "$LIB_DIR"; then
        fail "$LIB_DIR exists and doesn't look like compote: move it away first."
    fi
    if [ -e "$BIN_DIR/compote" ] && [ ! -L "$BIN_DIR/compote" ]; then
        fail "$BIN_DIR/compote exists and is not a link this script made: move it away first."
    fi
    if [ -n "${COMPOTE_FROM:-}" ]; then
        install_folder "$COMPOTE_FROM"
        return
    fi

    source="https://github.com/haksolot/compote/blob/main/docs/installation.md#from-source"
    case "$(uname -s)" in
        Linux) os=linux system=Linux ;;
        Darwin) os=macos system=macOS ;;
        *) fail "Prebuilt releases for this script are for Linux and macOS. For Windows, see https://github.com/haksolot/compote/blob/main/docs/installation.md" ;;
    esac
    command -v curl >/dev/null 2>&1 || fail "curl not found."
    command -v tar >/dev/null 2>&1 || fail "tar not found."
    machine="$(uname -m)"
    case "$machine" in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
        *) fail "No prebuilt release for $machine (only x86_64 and aarch64). Build from source: $source" ;;
    esac
    if [ "$os" = macos ] && [ "$arch" = x86_64 ]; then
        # A terminal that runs in Rosetta says x86_64 on Apple silicon too.
        [ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" = 1 ] \
            || fail "No prebuilt release for a Mac with an Intel processor. Build from source: $source"
        arch=aarch64
    fi

    if [ -n "${COMPOTE_VERSION:-}" ]; then
        tag="v${COMPOTE_VERSION#v}"
    else
        tag="$(latest_tag)"
    fi
    version="${tag#v}"
    name="compote-$version-$os-$arch"
    base="$RELEASES_URL/download/$tag"

    bold "Installing compote $tag for $system $arch"

    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
    trap 'exit 1' HUP INT TERM

    curl -fsSL -o "$work/SHA256SUMS" "$base/SHA256SUMS" \
        || fail "Could not download $base/SHA256SUMS: is $tag a compote release? See $RELEASES_URL"
    expected="$(awk -v file="$name.tar.gz" '$2 == file || $2 == "*" file { print $1; exit }' "$work/SHA256SUMS")"
    [ -n "$expected" ] || fail "SHA256SUMS of $tag lists no $name.tar.gz."

    curl -fL --progress-bar -o "$work/$name.tar.gz" "$base/$name.tar.gz" \
        || fail "Could not download $base/$name.tar.gz. Nothing was installed."
    actual="$(sha256_of "$work/$name.tar.gz")"
    [ "$actual" = "$expected" ] \
        || fail "Checksum mismatch for $name.tar.gz: SHA256SUMS says $expected, the download is $actual. Nothing was installed."
    ok "Checked $name.tar.gz against SHA256SUMS"

    mkdir -p "$work/unpacked"
    tar -xzf "$work/$name.tar.gz" -C "$work/unpacked" --strip-components=1 \
        || fail "Could not unpack $name.tar.gz. Nothing was installed."
    install_folder "$work/unpacked"
}

main "$@"
