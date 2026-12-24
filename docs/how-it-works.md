# How it works

## The pipeline

`compote dev` replaces what Xcode does when you press Run:

| Step | What happens | Built on |
|---|---|---|
| Build | Cross-compiles your package for `arm64-apple-ios` with the Swift toolchain and the iOS SDK extracted from `Xcode.xip`. | SwiftPM, swift-build |
| Asset catalogs | Compiles `.xcassets` (app icons, colour sets, image sets) into `Assets.car`, the app icon PNGs and the `CFBundleIcons` keys, in place of Xcode's `actool`, which only runs on macOS. See [Asset catalogs](#asset-catalogs). | A Rust port of [AssetKit](https://github.com/xtool-org/AssetKit); [resvg](https://github.com/linebender/resvg) for SVG |
| Provision | Registers the device, an App ID, a development certificate and a provisioning profile with your Apple account. | Apple Developer Services |
| Sign | Signs the app bundle with the certificate and entitlements. | [apple-codesign](https://github.com/indygreg/apple-platform-rs) (Rust) |
| Install | Uploads the app to the device over USB, or over Wi-Fi through a Remote Pairing tunnel, and installs it. | compote's own usbmux (usbmuxd on macOS), [idevice](https://github.com/jkcoxson/idevice) (Rust) |
| Launch | Launches the app and streams its output, logs and crash report. | [idevice](https://github.com/jkcoxson/idevice) (Rust) |

### Asset catalogs

| In a catalog | What compote does |
|---|---|
| App icon | One 1024 px PNG, or an image per size, with dark and tinted variants. Alternate icons too. |
| Colour set | Every colour space Xcode offers, system colours by name, dark and high-contrast variants. |
| Image set | PNG and JPEG at 1x, 2x and 3x, SVG drawn at each scale, dark variants, "Render As", slices. PNGs in Display P3 are converted to sRGB. |
| PDF images, SVGs with text or images in them | Stops the build: export as SVG with outlines, or as PNG. |
| Data sets, custom symbols, sprite atlases, AR resources, variants by size class or memory | Stops the build, with the path of the set and what to do instead. |

An Xcode project chooses its icon, its other icons and its accent colour with its build
settings (`ASSETCATALOG_COMPILER_APPICON_NAME` and the others), and `Image(.logo)` or
`Color.brand` work in its Swift code as in Xcode.

In a Swift package, put a catalog in a target's `resources` to look it up with
`Bundle.module`, or in `resources` of `compote.yml` to look it up in the app itself. The app
icon and `AccentColor` are found in either. The app icon is the set `Info.plist` names with
`CFBundleIconName`, else the only one, else `AppIcon`; the other sets are the icons the app
can change to. `iconPath` comes before a catalog. The generated Swift symbols are for Xcode
projects only: use `Image("Logo", bundle: .module)`.

iOS reads `Assets.car` in processes of its own, outside the app, so a wrong file harms the whole
phone. On 23 December 2026 one of compote's stopped iOS 27.3's icon service in a loop, and every
icon went until the app was removed. The list of an icon's sizes had the device beside the index
of each size; CoreUI reads both as one number, which did not fit where it goes, and aborts. The
list is now as Apple's `actool` writes it, and two things watch over it:

- compote reads back each `Assets.car` before writing it, and stops the build when it breaks a
  rule kept by 25 catalogs of iOS apps made with `actool`
  (`rust/crates/compote/src/build/assets/check.rs`).
- `scripts/check-assets-car.sh`, run by CI on macOS, has Apple's own CoreUI look up icons, images
  and colours in catalogs compiled by compote. The file that crashed the iPhone must crash it.

### Metal shaders

compote compiles `.metal` files with Apple's own compiler, which Apple publishes for Windows.
Its licence doesn't let compote carry it and the download needs your Apple ID, so you get it
yourself: "Metal Developer Tools for Windows", from
[Apple's downloads](https://developer.apple.com/download/all/?q=metal%20developer%20tools%20for%20windows).
Then run `compote metal-toolchain install <path to the .exe>`. Without it, an app that has
shaders stops at the start of its build.

- **Windows**: the tools run natively. Apple's installer asks for administrator rights and
  installs for every user, in `C:\Program Files\Metal Developer Tools`. compote also uses a copy
  you installed yourself, there, on the `PATH`, or in the folder that `COMPOTE_METAL` names, and
  never removes that one. They need Microsoft's Visual C++ Redistributable (x64).
- **Linux**: they run through [Wine](https://www.winehq.org), which you install, in a prefix of
  compote's own (`~/.config/compote/metal`).
- **macOS**: `xcodebuild -downloadComponent metalToolchain`.

| Where the shader is | Where it goes |
|---|---|
| A target of an Xcode project | `default.metallib` of the app, extension, framework or bundle, with the target's `MTL_` build settings |
| A target of a Swift package, declared as a resource: `resources: [.process("Shaders")]` | `default.metallib` of its resource bundle: `ShaderLibrary.bundle(.module)` |
| `resources` in `compote.yml` | `default.metallib` of the app: `ShaderLibrary.default` |

A `.metal` file that a manifest copies (`.copy`) is left as it is. The shaders of a static
library of an Xcode project are left out, with a warning, as it has no bundle.

### The linker

The `ld64.lld` in the Swift toolchain for Windows cannot link for Apple platforms, and LLD
before version 23 cannot read Xcode 27's library stubs. compote therefore builds its own
linker: `scripts/build-lld.sh` builds LLD 23.1.7 from LLVM's source release, pinned by
version and SHA-256 in the script, with only the AArch64 backend and a static C runtime, and
the `Linker` workflow (`.github/workflows/lld.yml`, run by hand) publishes it for Windows
x86_64 and Linux x86_64 and aarch64 as the release `lld-23.1.7`. On those hosts,
`compote sdk install` downloads the archive for the machine, checks it against the SHA-256
pinned in the source, and keeps the linker in the cache for later installs.

| File | Source | Size |
|---|---|---|
| `ld64.lld` (and `llvm-lib.exe` on Windows), LLD 23.1.7 | compote's `lld-23.1.7` GitHub release | 24 to 33 MB |
| `OpenAppleMacrosServer`, OpenAppleMacros 1.4.1 | compote's `oam-1.4.1` GitHub release | 4.5 to 5 MB |

### Apple's macros

SwiftUI's `@State`, `#Preview`, `@Entry` and the other macros of Apple's SDKs are
implemented by plugins that only run on macOS: without a replacement, a SwiftUI app using
them fails with "plugin for module 'SwiftUIMacros' not found". compote uses
[OpenAppleMacros](https://github.com/xtool-org/OpenAppleMacros) (MIT), which reimplements them
in one executable, `OpenAppleMacrosServer`, that swiftc runs as an external plugin server.
`scripts/build-oam.sh` builds it from the OpenAppleMacros tag pinned in the script (version
and commit) with the Swift runtime linked in statically, and the `Macros` workflow
(`.github/workflows/oam.yml`, run by hand) publishes it for Windows x86_64 and Linux x86_64
and aarch64 as the release `oam-<version>`, with a `SHA256SUMS` file. Bumping OpenAppleMacros
is changing `OAM_VERSION` and `OAM_COMMIT` in the script, running the workflow with publish,
then changing `VERSION` and the SHA-256s in `rust/crates/compote/src/sdk/macros.rs`.

`compote sdk install` downloads the archive for the machine once the SHA-256s are pinned in
the source, puts the server in the SDK's `toolset/bin` and an empty stub per macro module
(`<Module>.dll` on Windows, `lib<Module>.so` on Linux) in `toolset/plugins`, and the build
passes `-external-plugin-path` to swiftc when the server is there. Until the release exists,
compote installs no server by itself: give one with `compote sdk install --toolset <dir>` (a
directory with `bin/ld64.lld` and `bin/OpenAppleMacrosServer`, and the stubs in `plugins/`).

### Swift

`compote setup` downloads Swift 6.4.4 from swift.org, checks it against the SHA-256 pinned in the
source, and unpacks it in compote's cache. On Windows it also downloads Microsoft's C runtime and
Windows SDK files, once you confirm that you hold a Visual Studio licence.

| File | Source | Size |
|---|---|---|
| Swift 6.4.4 | `download.swift.org` | ~1.3 GB on Windows, ~1.1 GB on Linux |
| MSVC C runtime and Windows SDK files (Windows) | Microsoft's download servers | ~113 MB |

## Local Anisette

Apple's login servers expect every request to carry "Anisette" headers, which prove that
the request comes from a genuine Apple device. They are generated by Apple's ADI code,
which only exists on Apple platforms.

Most sideloading tools fetch these headers from a public server run by a third
party. That server sees your IP address and when you log in, and it is often unavailable.

compote generates the headers on your machine instead. It runs Apple's own ADI code from
macOS inside an ARM64 emulator, [Unicorn](https://www.unicorn-engine.org/). The method is that of
[swift-anisette](https://github.com/KishanBagaria/swift-anisette). Your credentials are
never part of Anisette: they go directly to Apple, protected by the SRP protocol.

The emulator is in a program of its own, `compote-adi`, because Unicorn's licence, the GPL version 2,
is not compote's. compote starts it when it needs headers, and gives it Apple's code and your
device identity through its standard input: it opens no file and no connection, and it ends with
compote. [Its protocol](../rust/crates/compote-adi-protocol/README.md) is documented.

### What is downloaded, once

| File | Source | Size |
|---|---|---|
| ADI runtime files, extracted from the public macOS restore image | `updates.cdn-apple.com` (Apple) | ~215 MB (only the needed parts of the image are fetched) |
| Restore image decryption key | `wkms-public.apple.com` (Apple) | small |

Every file is checked against a SHA-256 hash pinned in the source code before use. If a
file doesn't match, compote refuses to use it.

After that first download, generating Anisette takes under a second.

## Launching apps

Since iOS 17, a computer launches apps through CoreDevice services, which the device only
offers inside an encrypted tunnel and once a developer disk image is mounted.

compote does this with the
[idevice](https://github.com/jkcoxson/idevice) library. The tunnel runs entirely inside
the process, with its own TCP stack: no root, no network interface, no daemon.

The developer disk image is a file from Xcode that Apple doesn't ship in `Xcode.xip`.
compote downloads it once from the
[DeveloperDiskImage](https://github.com/doronz88/DeveloperDiskImage) repository, at a
pinned commit, and checks its SHA-256. To mount it, the device needs a signature that
Apple's signing server (`gs.apple.com`) issues for this device only, and that covers the
image's digest: the device refuses a modified image. compote sends Apple the device
identifiers this signature requires, as Xcode does. The image stays mounted until the
device restarts. compote asks before it mounts it on a
[device it has never worked with](commands.md#devices-compote-doesnt-know).

| File | Source | Size |
|---|---|---|
| Developer disk image (`Image.dmg`, trust cache, build manifest) | `raw.githubusercontent.com` (DeveloperDiskImage) | ~17 MB |

App output comes from the CoreDevice stdio service, log messages from the device's system
log, and crash reports from the device's crash report service, all read by compote.

## AirDrop and the Wi-Fi card (Linux)

In progress: compote has no AirDrop command yet, and no card is known to work.

AirDrop runs over AWDL, Apple's own Wi-Fi link, which an ordinary Wi-Fi connection cannot carry.
compote takes the computer's Wi-Fi card for the time of a transfer, through the kernel's own
driver: no other driver, no firmware.

- **The Wi-Fi is off meanwhile**, for half an hour at most. compote takes it down first, and only
  then uses channel 6, and no other: some cards lock up when they change band while connected.
- **A small helper does it**, `compote-awdl`, which `compote setup --airdrop` installs once with
  `sudo`. It has two rights, `CAP_NET_ADMIN` and `CAP_NET_RAW`, serves only the user who installed
  it, takes no name, path or command, and sends only AWDL frames. compote itself needs no right.
- **The Wi-Fi comes back** when the transfer ends, when it fails, and when compote or the helper is
  killed. If both are killed at once, the next use of AirDrop gives it back first; until then
  `nmcli device set <interface> managed yes` does, or a restart.
- **Only cards that AirDrop was tried on are taken.** The list is empty: a card is added after files
  went both ways with a real iPhone. Cards with no ad-hoc mode are left out.

The open risk is a crash of the whole computer. A user of [owly](https://github.com/t4t5/owly), which
does the same, reports that the kernel panics
[about one start in four](https://github.com/t4t5/owly/issues/123) on an Intel AX201. No cause is
known, and nothing compote does can give the card back from a panic: save your work first.

To remove the helper: `sudo rm -r /usr/local/libexec/compote-awdl /var/lib/compote-awdl`.

## What compote stores

In its config folder, `~/.config/compote` on Linux and macOS, `%APPDATA%\compote` on Windows:

| Path | Content |
|---|---|
| `data/` | Login token, Anisette provisioning state, team data. Readable only by you. |
| `darwin.xtoolsdk/` | The iOS and watchOS SDKs (~2 GB, or ~7 GB with `--full`). |
| `installs.json`, `installed/` | The apps compote installed, on which devices and until when they are signed, with a copy of each for [`compote refresh`](commands.md#refreshing-apps). Removed when you uninstall the app. |
| `devices/<udid>/` | The device's Remote Pairing record, saved by `compote wifi enable`, the address it last answered at over Wi-Fi, and an empty file `used` once you agreed to [work with the device](commands.md#devices-compote-doesnt-know). For an Apple Watch, the [trust record](commands.md#a-watch-app-with-a-free-account) with which compote installs apps on it; for its iPhone, `watch-forwards`, the ports to close if compote was cut short. Readable only by you. |

In its cache, `~/.cache/compote` on Linux, `%LOCALAPPDATA%\sh.compote` on Windows and
`~/Library/Caches/sh.compote` on macOS: Swift, Anisette's files, the developer disk image, the
linker, the macro server and the debugger's index. You can delete it; `compote setup` and the other
commands download again what they need.

In your project:

| Path | Content |
|---|---|
| `<project>/compote/crashes/` | Crash reports saved by `compote dev`. |
| `<project>/compote/` | Build output. |

If `XDG_CONFIG_HOME` or `XDG_CACHE_HOME` is set, compote uses `$XDG_CONFIG_HOME/compote`
and `$XDG_CACHE_HOME/compote` instead.

"Readable only by you" is set by compote on Linux and macOS; on Windows the files have the permissions
of your user folder.

`compote auth logout` removes the login token. To remove everything, delete these
folders.

## Reliability

Apple's login endpoint intermittently answers `HTTP 503`. compote retries `502`, `503`
and `504` responses up to six times with increasing delays (0.4 s to 4 s), so a login
doesn't fail halfway through two-factor authentication.
