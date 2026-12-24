#!/usr/bin/env bash
# Builds the compote archive of a release for this computer's system and processor.
#
#   ./scripts/build-release.sh v0.2.0
#
# Linux x86_64 and aarch64: run it in the image of release.Dockerfile (Ubuntu 22.04, so that the
# archive runs with glibc 2.35 or later). Windows x86_64: in Git Bash, with Rust, libclang and
# the C++ tools of Visual Studio 2022. .github/workflows/release.yml does both.
#
# Writes dist/compote-<version>-<os>-<arch>.tar.gz, or .zip on Windows, whose folder holds:
#
#   compote                    the program; it needs nothing beside it but, for doctor's device
#   compote-device             checks, this one
#   LICENSE                    compote's own licence
#   THIRD-PARTY-LICENSES.txt   those of the libraries compiled into both
#
# Left out: compote-mirror, which needs an FFmpeg that is not carried yet (TASK-2c45), and
# compote-awdl (TASK-4b1e).
#
# Environment:
#   COMPOTE_JOBS       parallel compile jobs (default: cargo's)
#   CARGO_TARGET_DIR   where to build (default: rust/target/release-<os>-<arch>)
set -euo pipefail

TAG="${1:?usage: build-release.sh <tag, e.g. v0.2.0>}"
[[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+[0-9A-Za-z.-]*$ ]] || { echo "error: '$TAG' is not a tag like v0.2.0" >&2; exit 1; }
VERSION="${TAG#v}"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

case "$(uname -s)" in
    Linux) os=linux exe='' ;;
    MINGW* | MSYS*) os=windows exe=.exe ;;
    *) echo "error: no release is built on $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) echo "error: no release is built for $(uname -m)" >&2; exit 1 ;;
esac
NAME="compote-$VERSION-$os-$arch"
DIST="$REPO_ROOT/dist"
STAGE="$DIST/$NAME"

# On Windows `python3` can be the Store's stub, which only opens the Store.
python=""
for candidate in python3 python; do
    if "$candidate" -c '' 2>/dev/null; then python="$candidate"; break; fi
done
[ -n "$python" ] || { echo "error: Python 3 is required" >&2; exit 1; }
command -v cargo >/dev/null || { echo "error: cargo is required" >&2; exit 1; }

# Programs of Windows get C:/ paths.
native() { if [ "$os" = windows ]; then cygpath -m "$1"; else printf '%s\n' "$1"; fi; }

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(native "$REPO_ROOT/rust/target/release-$os-$arch")}"
export COMPOTE_BUILD_VERSION="$TAG"
export CARGO_PROFILE_RELEASE_STRIP=symbols
# No path of the computer that builds in the programs.
flags=(--remap-path-prefix "$(native "$REPO_ROOT")=compote" --remap-path-prefix "$(native "${CARGO_HOME:-$HOME/.cargo}")=cargo"
    --remap-path-prefix "$(rustc --print sysroot)=rust")
if [ "$os" = windows ]; then
    # Microsoft's C runtime inside: vcruntime140.dll is not part of Windows.
    flags+=(-C target-feature=+crt-static)
    target=$arch-pc-windows-msvc
else
    # A bare Ubuntu has neither: liblzma goes inside, and so does GCC's libatomic, which
    # compote-anisette/build.rs links statically when the compiler has it.
    [ -f "$(cc -print-file-name=libatomic.a)" ] || { echo "error: the C compiler has no libatomic.a" >&2; exit 1; }
    export LZMA_API_STATIC=1
    target=$arch-unknown-linux-gnu
fi
# One string, separated by 0x1f: a path may hold spaces.
CARGO_ENCODED_RUSTFLAGS="$(IFS=$'\x1f'; printf '%s' "${flags[*]}")"
export CARGO_ENCODED_RUSTFLAGS
# Git Bash would take the C:/ in it for a list of paths, and rewrite it.
export MSYS2_ENV_CONV_EXCL=CARGO_ENCODED_RUSTFLAGS

cargo build --manifest-path "$(native "$REPO_ROOT/rust/Cargo.toml")" --release --locked \
    ${COMPOTE_JOBS:+-j "$COMPOTE_JOBS"} -p compote -p compote-device

rm -rf "$STAGE" "$DIST/$NAME".{tar.gz,zip}
mkdir -p "$STAGE"
built="$CARGO_TARGET_DIR/release"
cp "$built/compote$exe" "$built/compote-device$exe" "$REPO_ROOT/LICENSE" "$STAGE/"
"$python" -I "$(native "$REPO_ROOT/scripts/licences.py")" "$target" "$TAG" "$(native "$STAGE/THIRD-PARTY-LICENSES.txt")"

# Nothing but what every system has may be loaded beside the programs.
"$python" -I "$(native "$REPO_ROOT/scripts/check-libraries.py")" "$(native "$STAGE/compote$exe")" "$(native "$STAGE/compote-device$exe")"
printed="$("$STAGE/compote$exe" --version | tr -d '\r')"
[ "$printed" = "compote $TAG" ] || { echo "error: compote --version printed '$printed', expected 'compote $TAG'" >&2; exit 1; }

# C code keeps the paths of its sources, which the flags above don't reach.
if grep -aqiE "[/\\\\]$(basename "$HOME")[/\\\\]\.cargo[/\\\\]" "$STAGE/compote$exe" "$STAGE/compote-device$exe"; then
    echo "warning: the programs hold paths with the name of your account: try them, don't publish them" >&2
fi

if [ "$os" = windows ]; then
    # Windows' own tar writes zip archives; Git Bash's doesn't.
    archive="$NAME.zip"
    (cd "$DIST" && "$(cygpath -u "$SYSTEMROOT")/System32/tar.exe" -a -cf "$archive" "$NAME")
else
    archive="$NAME.tar.gz"
    tar -C "$DIST" --owner=0 --group=0 -czf "$DIST/$archive" "$NAME"
fi
rm -rf "$STAGE"
echo "$DIST/$archive"
