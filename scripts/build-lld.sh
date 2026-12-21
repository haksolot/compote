#!/usr/bin/env bash
# Builds compote's Mach-O linker, ld64.lld, from a pinned LLVM source release, and packages it
# as dist/ld64.lld-<llvm version>-<os>-<arch>.tar.gz.
#
#   scripts/build-lld.sh
#
# Hosts: Windows x86_64 (Git Bash, MSVC from Visual Studio 2022 or its Build Tools), Linux
# x86_64 and aarch64 (a C++17 compiler). Needs cmake, ninja, python3, curl, tar, xz.
# On Windows, the archive also holds llvm-lib.exe, which compote uses there.
#
# Bumping LLVM is changing LLVM_VERSION and LLVM_SHA256 below, nothing else.
#
# Environment:
#   LLD_WORK   working directory for the download, sources and build (default: build/lld)
#   LLD_DIST   where the archive goes (default: dist)
#   LLD_JOBS   parallel compile jobs (default: the number of CPUs)
#   LLD_KEEP   1 to keep the build directory afterwards (default: it is removed on success)

set -euo pipefail

LLVM_VERSION=23.1.7
# SHA-256 of llvm-project-$LLVM_VERSION.src.tar.xz from the llvmorg-$LLVM_VERSION release.
LLVM_SHA256=dad1251bcc0b96000c6dc68097b571b7de9794cb77c30c0adbd35d297de6923c

work=${LLD_WORK:-build/lld}
dist=${LLD_DIST:-dist}
jobs=${LLD_JOBS:-$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN)}

case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*) os=windows exe=.exe ;;
  Linux) os=linux exe= ;;
  *) echo "build-lld.sh: unsupported host $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) echo "build-lld.sh: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac
name=ld64.lld-$LLVM_VERSION-$os-$arch

# On Windows, take MSVC's environment from vcvarsall.bat when cl.exe is not on PATH already.
if [ "$os" = windows ] && ! command -v cl >/dev/null; then
  vswhere="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
  vs=$("$vswhere" -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 \
    -property installationPath | tr -d '\r')
  [ -n "$vs" ] || { echo "build-lld.sh: no Visual Studio with the x64 C++ tools found" >&2; exit 1; }
  # A batch file, since cmd mangles quotes on its command line; path conversion off, for /c.
  bat=$(mktemp --suffix=.bat)
  printf '@call "%s\\VC\\Auxiliary\\Build\\vcvarsall.bat" x64 >nul\r\n@set\r\n' "$vs" >"$bat"
  while IFS='=' read -r key value; do
    value=${value%$'\r'}
    case "$key" in
      Path | PATH) PATH=$(cygpath -u -p "$value"); export PATH ;;
      *[!A-Za-z0-9_]* | '') ;;
      *) export "$key=$value" ;;
    esac
  done < <(MSYS_NO_PATHCONV=1 cmd /c "$(cygpath -w "$bat")")
  rm -f "$bat"
  command -v cl >/dev/null || { echo "build-lld.sh: vcvarsall.bat did not put cl.exe on PATH" >&2; exit 1; }
fi

# Windows has its own tar.exe in System32, first on the PATH of GitHub's runners, which does
# not understand /c/... paths: use Git Bash's. curl gets native paths (see native below).
if [ "$os" = windows ] && [ -x /usr/bin/tar.exe ]; then
  tar() { /usr/bin/tar.exe "$@"; }
fi
# The path a native Windows program understands: the MSVC environment imported above carries
# MSYS_NO_PATHCONV=1, so Git Bash no longer converts arguments.
native() { if [ "$os" = windows ]; then cygpath -m "$1"; else printf '%s\n' "$1"; fi; }

mkdir -p "$work" "$dist"
work=$(cd "$work" && pwd)
dist=$(cd "$dist" && pwd)
tarball=$work/llvm-project-$LLVM_VERSION.src.tar.xz

if ! echo "$LLVM_SHA256  $tarball" | sha256sum -c --status 2>/dev/null; then
  echo "[Downloading] llvm-project-$LLVM_VERSION.src.tar.xz"
  curl -fSL --retry 3 -o "$(native "$tarball.part")" \
    "https://github.com/llvm/llvm-project/releases/download/llvmorg-$LLVM_VERSION/llvm-project-$LLVM_VERSION.src.tar.xz"
  echo "$LLVM_SHA256  $tarball.part" | sha256sum -c -
  mv "$tarball.part" "$tarball"
fi

# Only what an lld build reads: llvm (without tests and docs), lld, the shared cmake modules,
# third-party (siphash), LLVM libc's shared headers (llvm/CMakeLists.txt requires them), and
# libunwind's headers (lld's Mach-O port includes mach-o/compact_unwind_encoding.h).
src=$work/src
rm -rf "$src"
mkdir -p "$src"
top=llvm-project-$LLVM_VERSION.src
echo "[Extracting] the lld subset of the sources"
tar -xJf "$tarball" -C "$src" --strip-components=1 \
  --exclude="$top/llvm/test" --exclude="$top/llvm/unittests" --exclude="$top/llvm/docs" \
  --exclude="$top/llvm/utils/mlgo-utils" --exclude="$top/lld/test" --exclude="$top/lld/unittests" \
  --exclude="$top/third-party/benchmark" --exclude="$top/libc/test" --exclude="$top/libc/docs" \
  --exclude="$top/libc/benchmarks" --exclude="$top/libc/fuzzing" --exclude="$top/libc/utils" \
  "$top/llvm" "$top/lld" "$top/cmake" "$top/third-party" "$top/libc" "$top/libunwind/include"

# LLVM_TARGETS_TO_BUILD only feeds LTO (lld links every listed backend to compile bitcode
# inputs): AArch64 covers arm64 iOS bitcode. Plain object files link with any target list.
flags=(
  -G Ninja
  -DCMAKE_BUILD_TYPE=Release
  -DLLVM_ENABLE_PROJECTS=lld
  -DLLVM_TARGETS_TO_BUILD=AArch64
  -DLLVM_ENABLE_ASSERTIONS=OFF
  -DLLVM_INCLUDE_TESTS=OFF
  -DLLVM_INCLUDE_BENCHMARKS=OFF
  -DLLVM_INCLUDE_EXAMPLES=OFF
  -DLLVM_INCLUDE_DOCS=OFF
  -DLLVM_INCLUDE_UTILS=OFF
  -DLLVM_ENABLE_BINDINGS=OFF
  -DLLVM_ENABLE_ZLIB=OFF
  -DLLVM_ENABLE_ZSTD=OFF
  -DLLVM_ENABLE_LIBXML2=OFF
  -DLLVM_ENABLE_LIBEDIT=OFF
  -DLLVM_ENABLE_LIBPFM=OFF
  -DLLVM_ENABLE_CURL=OFF
  -DLLVM_ENABLE_HTTPLIB=OFF
  -DLLVM_PARALLEL_LINK_JOBS=1
)
if [ "$os" = windows ]; then
  # Static CRT: the executables need only Windows system DLLs. No DIA SDK: no msdia140.dll.
  flags+=(
    -DCMAKE_C_COMPILER=cl -DCMAKE_CXX_COMPILER=cl
    -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded
    -DLLVM_ENABLE_DIA_SDK=OFF
  )
  targets=(lld llvm-ar)
else
  flags+=(-DLLVM_STATIC_LINK_CXX_STDLIB=ON)
  targets=(lld)
fi

# cmake and ninja are native programs: on Windows they get C:/... paths.
build=$work/build
echo "[Configuring] LLVM $LLVM_VERSION"
cmake -S "$(native "$src/llvm")" -B "$(native "$build")" "${flags[@]}"
echo "[Building] ${targets[*]} with $jobs jobs"
ninja -C "$(native "$build")" -j "$jobs" "${targets[@]}"

stage=$work/$name
rm -rf "$stage"
mkdir -p "$stage"
# ld64.lld is lld under another name: lld picks its Mach-O flavor from argv[0].
cp "$build/bin/lld$exe" "$stage/ld64.lld$exe"
if [ "$os" = windows ]; then
  # Likewise llvm-ar runs as llvm-lib when called by that name.
  cp "$build/bin/llvm-ar$exe" "$stage/llvm-lib$exe"
fi
cp "$src/lld/LICENSE.TXT" "$stage/LICENSE.TXT"
"$stage/ld64.lld$exe" --version

tar -czf "$dist/$name.tar.gz" -C "$work" "$name"
(cd "$dist" && sha256sum "$name.tar.gz")

if [ "${LLD_KEEP:-0}" != 1 ]; then
  rm -rf "$build" "$src" "$stage"
fi
