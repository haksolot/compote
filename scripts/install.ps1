# Build compote from source and install it for the current user, on Windows.
#
#   .\scripts\install.ps1
#
# Needs Rust (https://rustup.rs), Visual Studio 2022 or its Build Tools with C++ and CMake, and
# libclang: set LIBCLANG_PATH to the folder of libclang.dll, such as the usr\bin of a Swift
# toolchain. get.ps1 does the installing, as for a prebuilt release, with the same variables:
# COMPOTE_INSTALL_DIR, COMPOTE_NO_PATH and COMPOTE_UNINSTALL.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$get = Join-Path $PSScriptRoot 'get.ps1'

if ($env:COMPOTE_UNINSTALL) { & $get; return }
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Rust not found: install it from https://rustup.rs' }

$saved = $env:COMPOTE_BUILD_VERSION, $env:COMPOTE_FROM
$stage = Join-Path ([IO.Path]::GetTempPath()) "compote-build-$([IO.Path]::GetRandomFileName())"
try {
    # The version compote prints: the tag of HEAD, else its commit, with -dirty for uncommitted
    # changes to tracked files.
    if (Get-Command git -ErrorAction SilentlyContinue) {
        $commit = git -C $root rev-parse HEAD
        if ($LASTEXITCODE -eq 0) {
            $tag = git -C $root tag --points-at HEAD --list 'v[0-9]*' | Select-Object -First 1
            $version = if ($tag) { $tag } else { "commit $commit" }
            if (git -C $root status --porcelain --untracked-files=no) { $version += '-dirty' }
            $env:COMPOTE_BUILD_VERSION = $version
        }
    }

    Write-Host 'Building compote (release). The first build takes several minutes.'
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'rust\target' }
    cargo build --manifest-path (Join-Path $root 'rust\Cargo.toml') --target-dir $target -p compote -p compote-device -p compote-adi --release --locked
    if ($LASTEXITCODE -ne 0) {
        throw 'The build failed. It needs the C++ tools and CMake of Visual Studio 2022, and LIBCLANG_PATH set to the folder of libclang.dll.'
    }

    [void] (New-Item -ItemType Directory -Path $stage)
    foreach ($file in 'compote.exe', 'compote-device.exe', 'compote-adi.exe') { Copy-Item -LiteralPath (Join-Path $target "release\$file") -Destination $stage }
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination $stage
    Copy-Item -LiteralPath (Join-Path $root 'rust\crates\compote-adi\COPYING') -Destination (Join-Path $stage 'COMPOTE-ADI-LICENSE.txt')
    $env:COMPOTE_FROM = $stage
    & $get
} finally {
    $env:COMPOTE_BUILD_VERSION, $env:COMPOTE_FROM = $saved
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
}
