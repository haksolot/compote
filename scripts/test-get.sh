#!/usr/bin/env bash
# Tests scripts/get.sh against a fake release served on localhost: no network needed.
#
#   ./scripts/test-get.sh
#
# Each case runs get.sh piped into sh, as `curl -fsSL .../get.sh | sh` does, with its own
# HOME, and checks what a user would see: the exit status, the output, and what landed
# under ~/.local.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
GET_SH="$REPO_ROOT/scripts/get.sh"
WORK="$(mktemp -d)"
trap 'kill "$server_pid" 2>/dev/null || true; rm -rf "$WORK"' EXIT

failures=0
pass() { printf '  \033[32m✓\033[0m %s\n' "$*"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$*"; failures=$((failures + 1)); }

# --- The fake release site -----------------------------------------------------------

SITE="$WORK/site"

# make_archive <version> <arch>: an archive laid out like build-release.sh's.
make_archive() {
    local version="$1" arch="$2" name="compote-$1-linux-$2"
    local stage="$WORK/stage/$name"
    mkdir -p "$stage/lib" "$stage/compote_Resources.bundle" "$SITE/download/v$version"
    printf '#!/bin/sh\necho "compote v%s"\n' "$version" >"$stage/compote"
    printf '#!/bin/sh\necho "compote-device %s"\n' "$arch" >"$stage/compote-device"
    echo "$arch" >"$stage/ARCH"
    chmod +x "$stage/compote" "$stage/compote-device"
    tar -C "$WORK/stage" -czf "$SITE/download/v$version/$name.tar.gz" "$name"
}

# make_release <version>: both archives and their SHA256SUMS.
make_release() {
    make_archive "$1" x86_64
    make_archive "$1" aarch64
    (cd "$SITE/download/v$1" && sha256sum ./*.tar.gz | sed 's| \./| |' >SHA256SUMS)
}

make_release 0.1.0
make_release 0.2.0
# v0.3.0: the x86_64 archive is a valid archive, but not the one its hash was published for.
make_release 0.3.0
echo tampered >"$WORK/stage/compote-0.3.0-linux-x86_64/tampered"
tar -C "$WORK/stage" -czf "$SITE/download/v0.3.0/compote-0.3.0-linux-x86_64.tar.gz" compote-0.3.0-linux-x86_64
# v0.4.0: SHA256SUMS has no line for the x86_64 archive.
make_release 0.4.0
sed -i '/x86_64/d' "$SITE/download/v0.4.0/SHA256SUMS"

# GitHub answers /releases/latest with a redirect to /releases/tag/<tag>.
cat >"$WORK/server.py" <<'EOF'
import http.server, os, sys

class Handler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/latest":
            self.send_response(302)
            self.send_header("Location", "/tag/v0.2.0")
            self.end_headers()
        elif self.path.startswith("/tag/"):
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"release page")
        else:
            super().do_GET()
    do_HEAD = do_GET
    def log_message(self, *args):
        pass

os.chdir(sys.argv[1])
server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
print(server.server_address[1], flush=True)
server.serve_forever()
EOF
python3 -I "$WORK/server.py" "$SITE" >"$WORK/port" &
server_pid=$!
for _ in $(seq 50); do [ -s "$WORK/port" ] && break; sleep 0.1; done
RELEASES_URL="http://127.0.0.1:$(cat "$WORK/port")"

# --- Running get.sh ---------------------------------------------------------------------

# A uname that reports the architecture the case asks for.
mkdir -p "$WORK/fakebin"
cat >"$WORK/fakebin/uname" <<'EOF'
#!/bin/sh
case "$1" in
    -m) echo "${FAKE_ARCH:-x86_64}" ;;
    *) echo Linux ;;
esac
EOF
chmod +x "$WORK/fakebin/uname"

# run <case> [VAR=value...]: runs get.sh | sh with a fresh HOME; sets $home, $out, $status.
run() {
    home="$WORK/home-$1"
    shift
    mkdir -p "$home"
    out="$WORK/out-$(basename "$home")"
    status=0
    env -i PATH="$WORK/fakebin:$PATH" HOME="$home" COMPOTE_RELEASES_URL="$RELEASES_URL" "$@" \
        sh <"$GET_SH" >"$out" 2>&1 || status=$?
}

installed_version() { "$home/.local/bin/compote" --version 2>/dev/null || echo "nothing installed"; }
installed_arch() { cat "$home/.local/lib/compote/ARCH" 2>/dev/null || echo "nothing installed"; }
show_output() { sed 's/^/      | /' "$out"; }

expect_installed() { # <description> <version> <arch>
    if [ "$status" -eq 0 ] && [ "$(installed_version)" = "compote v$2" ] && [ "$(installed_arch)" = "$3" ]; then
        pass "$1"
    else
        fail "$1: exit $status, installed '$(installed_version)' for '$(installed_arch)', expected compote v$2 for $3"
        show_output
    fi
}

expect_refused() { # <description> <pattern the output must contain>
    if [ "$status" -ne 0 ] && [ ! -e "$home/.local/lib/compote" ] && [ ! -e "$home/.local/bin/compote" ] \
        && grep -qi -- "$2" "$out"; then
        pass "$1"
    else
        fail "$1: exit $status, installed '$(installed_version)', output should mention '$2'"
        show_output
    fi
}

echo "get.sh against $RELEASES_URL"

run latest
expect_installed "installs the latest release" 0.2.0 x86_64
if [ -L "$home/.local/bin/compote" ] \
    && [ "$(readlink "$home/.local/bin/compote")" = "$home/.local/lib/compote/compote" ] \
    && [ -x "$home/.local/lib/compote/compote-device" ] \
    && [ -d "$home/.local/lib/compote/compote_Resources.bundle" ] \
    && [ -d "$home/.local/lib/compote/lib" ]; then
    pass "lays it out like install.sh: ~/.local/lib/compote, linked from ~/.local/bin"
else
    fail "layout under ~/.local"
    find "$home/.local" 2>&1 | sed 's/^/      | /' || true
fi
if grep -q "compote auth" "$out" && grep -q "compote sdk install" "$out" && grep -q "compote new" "$out"; then
    pass "prints the next steps"
else
    fail "next steps missing"
    show_output
fi
if grep -q "not in your PATH" "$out"; then
    pass "says when ~/.local/bin is not in PATH"
else
    fail "no PATH warning"
    show_output
fi

run aarch64 FAKE_ARCH=aarch64
expect_installed "picks the aarch64 archive on aarch64" 0.2.0 aarch64

run arm64 FAKE_ARCH=arm64
expect_installed "treats arm64 as aarch64" 0.2.0 aarch64

run riscv FAKE_ARCH=riscv64
expect_refused "refuses an architecture without a release" "riscv64"

run pinned COMPOTE_VERSION=0.1.0
expect_installed "COMPOTE_VERSION=0.1.0 pins that version" 0.1.0 x86_64

run pinned-v COMPOTE_VERSION=v0.1.0
expect_installed "COMPOTE_VERSION=v0.1.0 works too" 0.1.0 x86_64

run missing-version COMPOTE_VERSION=9.9.9
expect_refused "refuses a version that does not exist" "9.9.9"

run mismatch COMPOTE_VERSION=0.3.0
expect_refused "refuses an archive that does not match SHA256SUMS" "checksum"

run no-line COMPOTE_VERSION=0.4.0
expect_refused "refuses an archive SHA256SUMS does not list" "SHA256SUMS"

# A refused upgrade leaves the installed version in place.
run keep COMPOTE_VERSION=0.1.0
run keep COMPOTE_VERSION=0.3.0
if [ "$status" -ne 0 ] && [ "$(installed_version)" = "compote v0.1.0" ]; then
    pass "a refused upgrade keeps the installed version"
else
    fail "refused upgrade: exit $status, installed '$(installed_version)'"
    show_output
fi

# An upgrade replaces the previous install whole, as install.sh does.
run upgrade COMPOTE_VERSION=0.1.0
touch "$home/.local/lib/compote/stale-file"
run upgrade
if [ "$status" -eq 0 ] && [ "$(installed_version)" = "compote v0.2.0" ] && [ ! -e "$home/.local/lib/compote/stale-file" ]; then
    pass "an upgrade replaces the previous install"
else
    fail "upgrade: exit $status, installed '$(installed_version)'"
    show_output
fi

run prefix PREFIX="$WORK/home-prefix/opt"
if [ "$status" -eq 0 ] && [ "$("$WORK/home-prefix/opt/bin/compote" --version)" = "compote v0.2.0" ]; then
    pass "PREFIX installs elsewhere"
else
    fail "PREFIX: exit $status"
    show_output
fi

[ "$failures" -eq 0 ] || { echo "$failures failure(s)"; exit 1; }
echo "all passed"
