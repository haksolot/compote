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
GET_SH="${GET_SH:-$REPO_ROOT/scripts/get.sh}"
WORK="$(mktemp -d)"
RELEASES_URL=""
# Asked to quit, not killed: `python` may be a launcher whose child is the server.
trap '[ -z "$RELEASES_URL" ] || curl -s "$RELEASES_URL/quit" || true; rm -rf "$WORK"' EXIT
python=python3
python3 -c '' 2>/dev/null || python=python
# In Git Bash, `ln -s` copies unless told otherwise.
export MSYS=winsymlinks:nativestrict

failures=0
pass() { printf '  \033[32m✓\033[0m %s\n' "$*"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$*"; failures=$((failures + 1)); }

# --- The fake release site -----------------------------------------------------------

SITE="$WORK/site"

# make_archive <version> <arch> [os]: an archive laid out like build-release.sh's.
make_archive() {
    local version="$1" arch="$2" name="compote-$1-${3:-linux}-$2"
    local stage="$WORK/stage/$name"
    mkdir -p "$stage" "$SITE/download/v$version"
    printf '#!/bin/sh\necho "compote v%s"\n' "$version" >"$stage/compote"
    printf '#!/bin/sh\necho "compote-device %s"\n' "$arch" >"$stage/compote-device"
    printf '#!/bin/sh\necho "compote-adi %s"\n' "$arch" >"$stage/compote-adi"
    echo "$arch${3:+ $3}" >"$stage/ARCH"
    chmod +x "$stage"/compote*
    tar -C "$WORK/stage" -czf "$SITE/download/v$version/$name.tar.gz" "$name"
}

# make_release <version>: the archives and their SHA256SUMS.
make_release() {
    make_archive "$1" x86_64
    make_archive "$1" aarch64
    make_archive "$1" aarch64 macos
    (cd "$SITE/download/v$1" && sha256sum compote-*.tar.gz >SHA256SUMS)
}

make_release 0.1.0
make_release 0.2.0
# v0.1.0 was in Swift, with its libraries.
for arch in x86_64 aarch64; do
    stage="$WORK/stage/compote-0.1.0-linux-$arch"
    mkdir -p "$stage/lib" "$stage/compote_Resources.bundle"
    touch "$stage/lib/libswiftCore.so"
    tar -C "$WORK/stage" -czf "$SITE/download/v0.1.0/compote-0.1.0-linux-$arch.tar.gz" "compote-0.1.0-linux-$arch"
done
(cd "$SITE/download/v0.1.0" && sha256sum compote-*.tar.gz >SHA256SUMS)
# v0.3.0: the x86_64 archive is a valid archive, but not the one its hash was published for.
make_release 0.3.0
echo tampered >"$WORK/stage/compote-0.3.0-linux-x86_64/tampered"
tar -C "$WORK/stage" -czf "$SITE/download/v0.3.0/compote-0.3.0-linux-x86_64.tar.gz" compote-0.3.0-linux-x86_64
# v0.4.0: SHA256SUMS has no line for the x86_64 archive.
make_release 0.4.0
sed -i '/x86_64/d' "$SITE/download/v0.4.0/SHA256SUMS"
# v0.5.0: the server cuts the archives, see below.
make_release 0.5.0
# v0.6.0: the program doesn't start.
make_archive 0.6.0 x86_64
printf '#!/bin/sh\nexit 127\n' >"$WORK/stage/compote-0.6.0-linux-x86_64/compote"
tar -C "$WORK/stage" -czf "$SITE/download/v0.6.0/compote-0.6.0-linux-x86_64.tar.gz" compote-0.6.0-linux-x86_64
(cd "$SITE/download/v0.6.0" && sha256sum compote-*.tar.gz >SHA256SUMS)

# GitHub answers /releases/latest with a redirect to /releases/tag/<tag>.
cat >"$WORK/server.py" <<'EOF'
import http.server, os, sys

class Handler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/quit":
            os._exit(0)
        elif self.path == "/latest":
            self.send_response(302)
            self.send_header("Location", "/tag/v0.2.0")
            self.end_headers()
        elif self.path.startswith("/tag/"):
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"release page")
        elif "/compote-0.5.0-" in self.path:
            data = open("." + self.path, "rb").read()
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data[:len(data) // 2])
        else:
            super().do_GET()
    do_HEAD = do_GET
    def log_message(self, *args):
        pass

os.chdir(sys.argv[1])
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
print(server.server_address[1], flush=True)
server.serve_forever()
EOF
"$python" -I "$WORK/server.py" "$SITE" >"$WORK/port" &
server_pid=$!
for _ in $(seq 50); do [ -s "$WORK/port" ] && break; sleep 0.1; done
RELEASES_URL="http://127.0.0.1:$(tr -d '\r\n' <"$WORK/port")"

# --- Running get.sh ---------------------------------------------------------------------

# A uname that reports the system and the architecture the case asks for, and macOS' sysctl.
mkdir -p "$WORK/fakebin"
cat >"$WORK/fakebin/uname" <<'EOF'
#!/bin/sh
case "$1" in
    -m) echo "${FAKE_ARCH:-x86_64}" ;;
    *) echo "${FAKE_OS:-Linux}" ;;
esac
EOF
cat >"$WORK/fakebin/sysctl" <<'EOF'
#!/bin/sh
[ "$*" = "-n hw.optional.arm64" ] && [ -n "${FAKE_SILICON:-}" ] && echo 1
EOF
chmod +x "$WORK/fakebin/uname" "$WORK/fakebin/sysctl"

# launch <case> [VAR=value...]: runs get.sh | sh with the case's own HOME.
launch() {
    local home="$WORK/home-$1" out="$WORK/out-$1" status=0
    shift
    mkdir -p "$home"
    env -i PATH="$WORK/fakebin:$PATH" HOME="$home" MSYS="$MSYS" SYSTEMROOT="${SYSTEMROOT:-}" COMPOTE_RELEASES_URL="$RELEASES_URL" "$@" \
        sh <"$GET_SH" >"$out" 2>&1 || status=$?
    echo "$status" >"$out.status"
}
# look <case>: sets $home, $out and $status, once the case is done.
look() { home="$WORK/home-$1" out="$WORK/out-$1" status="$(cat "$WORK/out-$1.status")"; }
run() { launch "$@"; look "$1"; }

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

# The cases that need only one run, all at once.
launch latest &
launch aarch64 FAKE_ARCH=aarch64 &
launch arm64 FAKE_ARCH=arm64 &
launch riscv FAKE_ARCH=riscv64 &
launch mac FAKE_OS=Darwin FAKE_ARCH=arm64 FAKE_SILICON=1 &
launch rosetta FAKE_OS=Darwin FAKE_ARCH=x86_64 FAKE_SILICON=1 &
launch intel-mac FAKE_OS=Darwin FAKE_ARCH=x86_64 &
launch freebsd FAKE_OS=FreeBSD &
launch pinned COMPOTE_VERSION=0.1.0 &
launch pinned-v COMPOTE_VERSION=v0.1.0 &
launch missing-version COMPOTE_VERSION=9.9.9 &
launch mismatch COMPOTE_VERSION=0.3.0 &
launch no-line COMPOTE_VERSION=0.4.0 &
launch cut COMPOTE_VERSION=0.5.0 &
launch broken COMPOTE_VERSION=0.6.0 &
launch "with spaces" &
launch from COMPOTE_FROM="$WORK/stage/compote-0.2.0-linux-x86_64" COMPOTE_RELEASES_URL=http://127.0.0.1:1 &
launch prefix PREFIX="$WORK/home-prefix/opt" &
# Not a bare `wait`, which would wait for the server.
wait $(jobs -p | grep -vx "$server_pid")

look latest
expect_installed "installs the latest release" 0.2.0 x86_64
if [ -L "$home/.local/bin/compote" ] \
    && [ "$(readlink "$home/.local/bin/compote")" = "$home/.local/lib/compote/compote" ] \
    && [ -x "$home/.local/lib/compote/compote-device" ] && [ -x "$home/.local/lib/compote/compote-adi" ]; then
    pass "lays it out like install.sh: ~/.local/lib/compote, linked from ~/.local/bin"
else
    fail "layout under ~/.local"
    find "$home/.local" 2>&1 | sed 's/^/      | /' || true
fi
if grep -q "compote setup" "$out" && grep -q "compote auth login" "$out" && grep -q "compote new" "$out"; then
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

look aarch64
expect_installed "picks the aarch64 archive on aarch64" 0.2.0 aarch64

look arm64
expect_installed "treats arm64 as aarch64" 0.2.0 aarch64

look riscv
expect_refused "refuses an architecture without a release" "riscv64"

look mac
expect_installed "installs the macOS archive on a Mac with Apple silicon" 0.2.0 "aarch64 macos"
if grep -q "zprofile" "$out"; then pass "and names zsh's profile there"; else fail "no ~/.zprofile"; show_output; fi

look rosetta
expect_installed "and from a terminal in Rosetta" 0.2.0 "aarch64 macos"

look intel-mac
expect_refused "refuses a Mac with an Intel processor" "Intel"

look freebsd
expect_refused "refuses another system" "for Linux and macOS"

look pinned
expect_installed "COMPOTE_VERSION=0.1.0 pins that version" 0.1.0 x86_64

look pinned-v
expect_installed "COMPOTE_VERSION=v0.1.0 works too" 0.1.0 x86_64

look missing-version
expect_refused "refuses a version that does not exist" "9.9.9"

look mismatch
expect_refused "refuses an archive that does not match SHA256SUMS" "checksum"

look no-line
expect_refused "refuses an archive SHA256SUMS does not list" "SHA256SUMS"

look cut
expect_refused "refuses a download cut short" "Nothing was installed"

look broken
expect_refused "refuses a compote that does not start" "doesn't start"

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
mkdir -p "$home/.config/compote/data" "$home/.config/compote/darwin.xtoolsdk"
echo login >"$home/.config/compote/data/XTLAuthToken"
[ -e "$home/.local/lib/compote/lib/libswiftCore.so" ] || fail "the fake 0.1.0 has no Swift library"
run upgrade
if [ "$status" -eq 0 ] && [ "$(installed_version)" = "compote v0.2.0" ] && [ "$(ls -A "$home/.local/lib")" = compote ] \
    && [ "$(ls -A "$home/.local/lib/compote" | tr '\n' ' ')" = "ARCH compote compote-adi compote-device " ]; then
    pass "an upgrade over 0.1.0 leaves no file of the Swift one"
else
    fail "upgrade: exit $status, installed '$(installed_version)'"
    show_output
fi

if [ "$(cat "$home/.config/compote/data/XTLAuthToken")" = login ] && [ -d "$home/.config/compote/darwin.xtoolsdk" ]; then
    pass "and keeps the login and the SDK"
else
    fail "the upgrade touched ~/.config/compote"
fi

run upgrade
expect_installed "a second run changes nothing" 0.2.0 x86_64

run upgrade COMPOTE_UNINSTALL=1
if [ "$status" -eq 0 ] && [ ! -e "$home/.local/lib/compote" ] && [ ! -L "$home/.local/bin/compote" ] \
    && [ -e "$home/.config/compote/data/XTLAuthToken" ] && grep -qF "$home/.config/compote" "$out"; then
    pass "uninstalls, and says that the login and the SDK stay"
else
    fail "uninstall: exit $status"
    show_output
fi
run upgrade COMPOTE_UNINSTALL=1
expect_refused "says when there is nothing to uninstall" "not installed"

# Folders and programs of the user's own are not deleted.
mkdir -p "$WORK/home-foreign/.local/lib/compote"
echo mine >"$WORK/home-foreign/.local/lib/compote/thesis.txt"
for variable in COMPOTE_VERSION=0.2.0 COMPOTE_UNINSTALL=1; do
    run foreign "$variable"
    if [ "$status" -ne 0 ] && [ -e "$home/.local/lib/compote/thesis.txt" ] && grep -q "doesn't look like compote" "$out"; then
        pass "leaves a folder that is not compote's alone ($variable)"
    else
        fail "foreign folder, $variable: exit $status"
        show_output
    fi
done
mkdir -p "$WORK/home-program/.local/bin"
echo mine >"$WORK/home-program/.local/bin/compote"
run program
if [ "$status" -ne 0 ] && [ "$(cat "$home/.local/bin/compote")" = mine ]; then
    pass "leaves a program named compote alone"
else
    fail "program named compote: exit $status"
    show_output
fi

look "with spaces"
expect_installed "installs in a path with spaces" 0.2.0 x86_64

look from
expect_installed "installs from a folder, as install.sh does" 0.2.0 x86_64

look prefix
if [ "$status" -eq 0 ] && [ "$("$WORK/home-prefix/opt/bin/compote" --version)" = "compote v0.2.0" ]; then
    pass "PREFIX installs elsewhere"
else
    fail "PREFIX: exit $status"
    show_output
fi

[ "$failures" -eq 0 ] || { echo "$failures failure(s)"; exit 1; }
echo "all passed"
