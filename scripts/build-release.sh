#!/usr/bin/env bash
# Builds the compote archive of a release for this computer's system and processor.
#
#   ./scripts/build-release.sh v0.2.0
#
# Linux x86_64 and aarch64: run it in the image of release.Dockerfile (Ubuntu 22.04, so that the
# archive runs with glibc 2.35 or later). Windows x86_64: in Git Bash, with Rust, libclang and
# the C++ tools of Visual Studio 2022. macOS on Apple silicon: with Rust, CMake and Xcode's command
# line tools; the archive runs on macOS 11 or later. .github/workflows/release.yml does them all.
#
# Writes dist/compote-<version>-<os>-<arch>.tar.gz, or .zip on Windows, whose folder holds:
#
#   compote                    the program
#   compote-device             looks at the iPhone for `compote doctor`
#   compote-adi                runs Apple's ADI code for logins; a program of its own, under the GPL
#   LICENSE                    compote's own licence
#   THIRD-PARTY-LICENSES.txt   those of the libraries compiled into the first two
#   COMPOTE-ADI-LICENSE.txt    that of the third one, and where its complete source is
#
# compote-adi is built from the archive of its source, dist/compote-adi-<version>-source.tar.gz,
# which has to be published with the others: the GPL asks for it (docs/releasing.md).
#
# Left out: compote-mirror, which needs an FFmpeg that is not carried yet (TASK-2c45), and
# compote-awdl (TASK-4b1e).
#
# Environment:
#   COMPOTE_JOBS         parallel compile jobs (default: cargo's)
#   CARGO_TARGET_DIR     where to build (default: rust/target/release-<os>-<arch>)
#   COMPOTE_ADI_SOURCE   the source archive, when scripts/adi-source.py has already made it
set -euo pipefail

TAG="${1:?usage: build-release.sh <tag, e.g. v0.2.0>}"
[[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+[0-9A-Za-z.-]*$ ]] || { echo "error: '$TAG' is not a tag like v0.2.0" >&2; exit 1; }
VERSION="${TAG#v}"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

case "$(uname -s)" in
    Linux) os=linux exe='' ;;
    MINGW* | MSYS*) os=windows exe=.exe ;;
    Darwin) os=macos exe='' ;;
    *) echo "error: no release is built on $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) echo "error: no release is built for $(uname -m)" >&2; exit 1 ;;
esac
[ "$os-$arch" != macos-x86_64 ] || { echo "error: no release is built for Intel Macs" >&2; exit 1; }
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
adi="$CARGO_TARGET_DIR/adi-source"
flags=(--remap-path-prefix "$(native "$REPO_ROOT")=compote" --remap-path-prefix "$adi=compote-adi" --remap-path-prefix "$(native "${CARGO_HOME:-$HOME/.cargo}")=cargo"
    --remap-path-prefix "$(rustc --print sysroot)=rust")
if [ "$os" = windows ]; then
    # Microsoft's C runtime inside: vcruntime140.dll is not part of Windows.
    flags+=(-C target-feature=+crt-static)
    target=$arch-pc-windows-msvc
elif [ "$os" = macos ]; then
    # The first macOS for Apple silicon, for Rust, C and CMake alike.
    export MACOSX_DEPLOYMENT_TARGET=11.0
    # liblzma inside, and no library of Homebrew: build scripts find them through pkg-config.
    export LZMA_API_STATIC=1 PKG_CONFIG=/usr/bin/false
    target=$arch-apple-darwin
else
    # A bare Ubuntu has neither: liblzma goes inside, and so does GCC's libatomic, which
    # compote-adi/build.rs links statically when the compiler has it.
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

"$python" -I "$(native "$REPO_ROOT/scripts/licences.py")" check
source="${COMPOTE_ADI_SOURCE:-}"
if [ -z "$source" ]; then
    source="$DIST/compote-adi-$VERSION-source.tar.gz"
    "$python" -I "$(native "$REPO_ROOT/scripts/adi-source.py")" "$TAG" "$(native "$DIST")"
fi
rm -rf "$adi"
mkdir -p "$adi"
tar -xzf - -C "$adi" --strip-components=1 <"$source"
# From its folder, where cargo reads that the libraries are in vendor/.
(cd "$adi" && cargo build --release --frozen ${COMPOTE_JOBS:+-j "$COMPOTE_JOBS"})

rm -rf "$STAGE" "$DIST/$NAME".{tar.gz,zip}
mkdir -p "$STAGE"
built="$CARGO_TARGET_DIR/release"
cp "$built/compote$exe" "$built/compote-device$exe" "$built/compote-adi$exe" "$REPO_ROOT/LICENSE" "$STAGE/"
"$python" -I "$(native "$REPO_ROOT/scripts/licences.py")" write "$target" "$TAG" "$(native "$STAGE")"

if [ "$os" = macos ]; then
    # Apple silicon only runs signed code. The linker has signed each program, without a
    # certificate; stripping them must not have broken that.
    for program in compote compote-device compote-adi; do
        codesign --verify --strict --verbose=2 "$STAGE/$program"
        codesign --display --verbose=2 "$STAGE/$program" 2>&1 | grep -E '^Signature=adhoc' \
            || { echo "error: $program has another signature than the linker's" >&2; exit 1; }
    done
fi

# Nothing but what every system has may be loaded beside the programs.
"$python" -I "$(native "$REPO_ROOT/scripts/check-libraries.py")" "$(native "$STAGE/compote$exe")" \
    "$(native "$STAGE/compote-device$exe")" "$(native "$STAGE/compote-adi$exe")"
printed="$("$STAGE/compote$exe" --version | tr -d '\r')"
[ "$printed" = "compote $TAG" ] || { echo "error: compote --version printed '$printed', expected 'compote $TAG'" >&2; exit 1; }
# compote starts the one beside it, and says which it is. A configuration of its own: doctor reads it.
empty="$(mktemp -d)"
report="$(APPDATA="$(native "$empty")" XDG_CONFIG_HOME="$empty" COMPOTE_ADI='' "$STAGE/compote$exe" doctor --no-devices || true)"
rm -rf "$empty"
[[ "$report" == *"compote-adi $TAG found"* ]] || { echo "error: compote can't use compote-adi: $report" >&2; exit 1; }

# C code keeps the paths of its sources, which the flags above don't reach.
if grep -aqiE "[/\\\\]$(basename "$HOME")[/\\\\]\.cargo[/\\\\]" "$STAGE/"compote{,-device,-adi}"$exe"; then
    echo "warning: the programs hold paths with the name of your account: try them, don't publish them" >&2
fi

if [ "$os" = windows ]; then
    # Windows' own tar writes zip archives; Git Bash's doesn't.
    archive="$NAME.zip"
    (cd "$DIST" && "$(cygpath -u "$SYSTEMROOT")/System32/tar.exe" -a -cf "$archive" "$NAME")
elif [ "$os" = macos ]; then
    # Without the ._ files macOS' tar makes of extended attributes.
    archive="$NAME.tar.gz"
    COPYFILE_DISABLE=1 tar -C "$DIST" --uid 0 --gid 0 -czf "$DIST/$archive" "$NAME"
else
    archive="$NAME.tar.gz"
    tar -C "$DIST" --owner=0 --group=0 -czf "$DIST/$archive" "$NAME"
fi
rm -rf "$STAGE"
echo "$DIST/$archive"
