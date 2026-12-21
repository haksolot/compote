#!/usr/bin/env bash
# Builds OpenAppleMacrosServer, the open source implementation of Apple's SDK macros
# (@State, #Preview, @Observable's SwiftUI companions, @Generable...), from a pinned
# OpenAppleMacros tag, and packages it as dist/OpenAppleMacrosServer-<version>-<os>-<arch>.tar.gz.
#
#   scripts/build-oam.sh
#
# Hosts: Windows x86_64 (Git Bash, Swift for Windows with its static SDK libraries, Visual
# Studio's C++ redistributable files) and Linux x86_64 and aarch64 (Swift with its Static Linux
# SDK installed: `swift sdk install`, as the Macros workflow does). Needs swift, git, tar.
#
# Bumping OpenAppleMacros is changing OAM_VERSION and OAM_COMMIT below, nothing else:
# swift-syntax comes pinned by the tag's Package.resolved, which the build refuses to update.
#
# The archive holds OpenAppleMacrosServer[.exe] (and on Windows the Visual C++ runtime DLLs it
# loads, which Microsoft lets applications ship beside them), info.json ({"plugins": [<macro modules>]},
# the same file as xtool's archives, from which compote writes the plugin stubs swiftc looks
# for) and LICENSE.md.
#
# Environment:
#   OAM_WORK   working directory for the sources and build (default: build/oam)
#   OAM_DIST   where the archive goes (default: dist)
#   OAM_JOBS   parallel compile jobs (default: the number of CPUs)
#   OAM_KEEP   1 to keep the build directory afterwards (default: it is removed on success)

set -euo pipefail

OAM_VERSION=1.4.1
# The commit the v$OAM_VERSION tag of github.com/xtool-org/OpenAppleMacros points to.
OAM_COMMIT=b29af51df1f1d6d4168c73955ad247ca1d1866ad

work=${OAM_WORK:-build/oam}
dist=${OAM_DIST:-dist}
jobs=${OAM_JOBS:-$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN)}

case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*) os=windows exe=.exe ;;
  Linux) os=linux exe= ;;
  *) echo "build-oam.sh: unsupported host $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) echo "build-oam.sh: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac
name=OpenAppleMacrosServer-$OAM_VERSION-$os-$arch

# Windows has its own tar.exe in System32, first on the PATH of GitHub's runners, which does
# not understand /c/... paths: use Git Bash's.
if [ "$os" = windows ] && [ -x /usr/bin/tar.exe ]; then
  tar() { /usr/bin/tar.exe "$@"; }
fi
# The path a native Windows program (swift) understands, whatever MSYS_NO_PATHCONV says.
native() { if [ "$os" = windows ]; then cygpath -m "$1"; else printf '%s\n' "$1"; fi; }

mkdir -p "$work" "$dist"
work=$(cd "$work" && pwd)
dist=$(cd "$dist" && pwd)
src=$work/src

echo "[Fetching] OpenAppleMacros v$OAM_VERSION"
rm -rf "$src"
git -c advice.detachedHead=false clone --quiet --depth 1 --branch "v$OAM_VERSION" \
  https://github.com/xtool-org/OpenAppleMacros.git "$src"
actual=$(git -C "$src" rev-parse HEAD)
if [ "$actual" != "$OAM_COMMIT" ]; then
  echo "build-oam.sh: v$OAM_VERSION is $actual, expected $OAM_COMMIT" >&2
  exit 1
fi

# Swift's runtime is linked in statically. On Windows the executable then needs only system
# DLLs and the Visual C++ runtime, shipped beside it below. On Linux the Static Linux SDK links
# musl in too: the executable needs nothing, whatever the distribution and its glibc.
# --force-resolved-versions builds swift-syntax at the revision Package.resolved names, or fails.
if [ "$os" = windows ]; then
  target=(--static-swift-stdlib)
else
  target=(--swift-sdk "$arch-swift-linux-musl")
fi
echo "[Building] OpenAppleMacrosServer with $jobs jobs"
swift build --package-path "$(native "$src")" --scratch-path "$(native "$work/build")" \
  -c release --product OpenAppleMacrosServer "${target[@]}" \
  --force-resolved-versions -j "$jobs"
bin=$(swift build --package-path "$(native "$src")" --scratch-path "$(native "$work/build")" \
  -c release "${target[@]}" --show-bin-path | tr -d '\r')
[ "$os" = windows ] && bin=$(cygpath -u "$bin")

stage=$work/$name
rm -rf "$stage"
mkdir -p "$stage"
# Without its symbol table: on Windows 12 MB instead of 52 MB. llvm-strip comes with Swift
# for Windows, binutils' strip with the swift images on Linux.
if [ "$os" = windows ]; then
  llvm-strip -o "$stage/OpenAppleMacrosServer.exe" "$bin/OpenAppleMacrosServer.exe"
  # The Visual C++ runtime the server imports (MSVCP140.dll, VCRUNTIME140.dll, and
  # VCRUNTIME140_1.dll which MSVCP140.dll imports), from the redistributable files of the
  # newest Visual Studio: Windows loads DLLs from the executable's directory first.
  vswhere=$(cygpath -u "$(printenv 'ProgramFiles(x86)')")/"Microsoft Visual Studio/Installer/vswhere.exe"
  vs=$(cygpath -u "$("$vswhere" -latest -products '*' -property installationPath | tr -d '\r')")
  crt=$(ls -d "$vs"/VC/Redist/MSVC/*/x64/Microsoft.VC*.CRT | sort -V | tail -n 1)
  echo "[Runtime] $crt"
  for dll in msvcp140.dll vcruntime140.dll vcruntime140_1.dll; do
    cp "$crt/$dll" "$stage/$dll"
  done
else
  strip -o "$stage/OpenAppleMacrosServer" "$bin/OpenAppleMacrosServer"
fi
# The macro modules the server answers for, as the upstream Makefile lists them.
modules=$(cd "$src/Sources" && ls -d *Macros | sort)
printf '{"plugins":[%s]}\n' "$(printf '"%s",' $modules | sed 's/,$//')" >"$stage/info.json"
cp "$src/LICENSE.md" "$stage/LICENSE.md"
cat "$stage/info.json"

# The server speaks the compiler plugin protocol on stdin/stdout: an empty input must make
# it exit cleanly, which proves it starts (no missing DLL or shared library).
"$stage/OpenAppleMacrosServer$exe" </dev/null

tar -czf "$dist/$name.tar.gz" -C "$work" "$name"
(cd "$dist" && sha256sum "$name.tar.gz")

if [ "${OAM_KEEP:-0}" != 1 ]; then
  rm -rf "$work/build" "$src" "$stage"
fi
