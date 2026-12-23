<div align="center">

# compote 🍎

**Build, sign and run native iOS apps from Linux.**<br>
No Mac. No third-party servers.

[![CI](https://github.com/haksolot/compote/actions/workflows/ci.yml/badge.svg)](https://github.com/haksolot/compote/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platform: Linux](https://img.shields.io/badge/platform-Linux-FCC624?logo=linux&logoColor=black)](docs/installation.md)
[![Swift 6.4+](https://img.shields.io/badge/Swift-6.4%2B-F05138?logo=swift&logoColor=white)](https://swift.org/install/linux)
[![Rust: preview](https://img.shields.io/badge/Rust-preview-B7410E?logo=rust&logoColor=white)](rust/)
[![Status: alpha](https://img.shields.io/badge/status-alpha-orange.svg)](#project-status)

</div>

```bash
compote new Hello && cd Hello
compote dev        # build → sign → install → launch on your iPhone, with its console
```

compote cross-compiles real arm64 iOS apps with the Swift toolchain and Apple's iOS SDK
(extracted from your own `Xcode.xip`), signs them with your Apple ID (a free account
works), and installs them on your iPhone or iPad.

## Why compote

compote is a fork of [xtool](https://github.com/xtool-org/xtool) built around one rule:
**everything runs on your machine.**

- **Local Anisette.** Apple's login requires device headers called Anisette. Other Linux
  tools fetch them from a public third-party server, which is often down. compote
  generates them locally, in under a second, by emulating Apple's own code.
- **Reliable login.** Apple's login service intermittently answers HTTP 503. compote
  retries automatically, so a login doesn't fail halfway through two-factor
  authentication.
- **Your credentials only go to Apple.**
- **Made for day-to-day work.** `compote dev` launches the app and shows its output, logs
  and crash backtraces, like Xcode's Run, over USB or Wi-Fi. Project templates (app, tabs, widget),
  dev/staging/prod environments, and `compote doctor` to diagnose your setup.

Read [How it works](docs/how-it-works.md) for the details, including exactly what is
downloaded and stored.

## Quick start

You need Linux (x86_64 or arm64), Swift 6.4+, `usbmuxd`, an Apple ID, and `Xcode.xip`
downloaded from <https://developer.apple.com/download/all/?q=Xcode>.

```bash
curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | sh
compote auth                                       # log in with your Apple ID
compote sdk install ~/Downloads/Xcode_27.3.xip     # extract the iOS SDK
compote doctor                                     # check that everything is ready
```

The first line installs the latest [prebuilt release](docs/installation.md#2-install-compote)
to `~/.local`, after checking it against the release's `SHA256SUMS`; set
`COMPOTE_VERSION=0.1.0` to pin a version. To build compote from source instead (this also
needs Rust), clone the repository and run `./scripts/install.sh`.

Then create an app, plug in your iPhone, and run `compote dev`. The first time, enable
Developer Mode and trust your certificate on the iPhone: the
[getting started guide](docs/getting-started.md) walks you through it.

## Documentation

| | |
|---|---|
| [Installation](docs/installation.md) | Prerequisites, compote, Apple ID, iOS SDK |
| [Getting started](docs/getting-started.md) | Your first app on your iPhone |
| [Configuration](docs/configuration.md) | `compote.yml` reference: icon, Info.plist, extensions, dev/prod environments |
| [Commands](docs/commands.md) | Every command and its options |
| [How it works](docs/how-it-works.md) | Build pipeline, local Anisette, privacy |
| [Troubleshooting](docs/troubleshooting.md) | Common errors and fixes |
| [Migrating from xtool](docs/migrating-from-xtool.md) | Reuse your xtool setup and projects |

## Free Apple ID limits

These are Apple's rules: apps signed with a free Apple ID expire after **7 days** (run
`compote dev` again, or [`compote refresh`](docs/commands.md#refreshing-apps)), with up to 3 sideloaded apps per device and 10 App
IDs per 7 days. A paid Apple Developer account removes these limits.

## Project status

compote is alpha software. The current implementation, in [`swift/`](swift/), is a
working proof of concept based on xtool: we build, sign, install and launch SwiftUI
apps, with their console, over USB or Wi-Fi, on an iPhone running iOS 27.3. A Rust implementation, in
[`rust/`](rust/), replaces it step by step; the device layer (`compote-device`) is
already in Rust.

Next: a one-line installer for the prebuilt releases, Windows support (WSL2 first, then
native through the Rust implementation), and reinstall on save.

The plan lives in the repository as [ank](https://github.com/haksolot/ank) tasks and
architecture decisions, in `.ank/`. With ank installed, `ank graph` shows the tasks in
order, `ank find --status open` what remains, and `ank tui` browses everything.

## Credits

- [xtool](https://github.com/xtool-org/xtool) by Kabir Oberai and contributors. Its full
  git history is kept under `swift/`.
- [swift-anisette](https://github.com/KishanBagaria/swift-anisette) by Kishan Bagaria,
  vendored in `swift/Vendor/`, and the local Anisette integration from xtool
  [#443](https://github.com/xtool-org/xtool/pull/443).
- [idevice](https://github.com/jkcoxson/idevice) by Jackson Coxson, which `compote-device`
  uses to install and launch apps, stream the system log, pair for Wi-Fi and read crash
  reports.
- [libimobiledevice](https://libimobiledevice.org/) and
  [usbmuxd](https://github.com/libimobiledevice/usbmuxd).

compote is not affiliated with or endorsed by Apple Inc. Apple, iPhone, iPad, iOS and
Xcode are trademarks of Apple Inc.

## License

[MIT](LICENSE).
