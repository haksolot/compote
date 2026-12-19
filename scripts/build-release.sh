#!/usr/bin/env bash
# Build a prebuilt compote archive for the current Linux architecture.
#
#   ./scripts/build-release.sh v0.1.0
#
# Meant to run in the swift/Dockerfile `dev` image (Ubuntu 22.04, so the archive needs
# glibc 2.35 or later), as .github/workflows/release.yml does. Writes
# dist/compote-<version>-linux-<arch>.tar.gz, whose folder holds compote, compote-device,
# the resource bundles, and in lib/ every shared library they need except the C and C++
# runtimes every Linux system has. Neither Swift nor Rust is needed to run it.
set -euo pipefail

TAG="${1:?usage: build-release.sh <tag, e.g. v0.1.0>}"
VERSION="${TAG#v}"
ARCH="$(uname -m)"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NAME="compote-$VERSION-linux-$ARCH"
DIST="$REPO_ROOT/dist"
STAGE="$DIST/$NAME"

# Separate build folders, so a build in the container never mixes with one on the host.
SCRATCH="$REPO_ROOT/swift/.build/release-$ARCH"
export CARGO_TARGET_DIR="$REPO_ROOT/rust/target/release-$ARCH"

for tool in patchelf cargo; do
    command -v "$tool" >/dev/null || { echo "error: $tool is required" >&2; exit 1; }
done

# The version compote prints; passing it also keys SwiftPM's manifest cache (see install.sh).
export XTOOL_VERSION="$TAG"
swift build --package-path "$REPO_ROOT/swift" --scratch-path "$SCRATCH" --product compote -c release
bin_path="$(swift build --package-path "$REPO_ROOT/swift" --scratch-path "$SCRATCH" --product compote -c release --show-bin-path)"
cargo build --manifest-path "$REPO_ROOT/rust/Cargo.toml" -p compote-device --release --locked

rm -rf "$STAGE" "$DIST/$NAME.tar.gz"
mkdir -p "$STAGE/lib"
cp "$bin_path/compote" "$CARGO_TARGET_DIR/release/compote-device" "$STAGE/"
cp -a "$bin_path"/*.bundle "$STAGE/"
strip "$STAGE/compote" "$STAGE/compote-device"
cp "$REPO_ROOT/LICENSE" "$STAGE/"

# Every library compote loads, except the system's C and C++ runtimes.
ldd "$STAGE/compote" | awk '$2 == "=>" && $3 ~ /^\// { print $3 }' | while read -r library; do
    case "$(basename "$library")" in
        ld-linux*|libc.so*|libm.so*|libdl.so*|librt.so*|libpthread.so*|libresolv.so*|libutil.so*|libgcc_s.so*|libstdc++.so*) ;;
        *) cp -L "$library" "$STAGE/lib/" ;;
    esac
done
patchelf --set-rpath '$ORIGIN/lib' "$STAGE/compote"
for library in "$STAGE"/lib/*.so*; do
    patchelf --set-rpath '$ORIGIN' "$library"
done

# The archive must not depend on anything left out: no library may be missing.
if ldd "$STAGE/compote" | grep -q 'not found'; then
    ldd "$STAGE/compote" | grep 'not found' >&2
    exit 1
fi
printed="$("$STAGE/compote" --version)"
[ "$printed" = "compote $TAG" ] || { echo "error: compote --version printed '$printed', expected 'compote $TAG'" >&2; exit 1; }

tar -C "$DIST" -czf "$DIST/$NAME.tar.gz" "$NAME"
echo "$DIST/$NAME.tar.gz"
