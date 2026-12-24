<div align="center">

# compote 🍎

**Build, sign and run native iOS and Apple Watch apps from Windows and Linux.**<br>
No Mac. No third-party servers.

[![CI](https://github.com/haksolot/compote/actions/workflows/ci.yml/badge.svg)](https://github.com/haksolot/compote/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platform: Windows and Linux](https://img.shields.io/badge/platform-Windows%20%7C%20Linux-0078D4)](docs/installation.md)
[![Written in Rust](https://img.shields.io/badge/written%20in-Rust-B7410E?logo=rust&logoColor=white)](rust/)
[![Status: alpha](https://img.shields.io/badge/status-alpha-orange.svg)](#project-status)

</div>

```bash
compote new Hello && cd Hello
compote dev        # build → sign → install → launch on your iPhone, with its console
```

compote cross-compiles real arm64 iOS apps with the Swift toolchain and Apple's iOS SDK
(extracted from your own `Xcode.xip`), signs them with your Apple ID (a free account
works), and installs them on your iPhone or iPad, and their watch app on your Apple Watch.

## Why compote

compote is a fork of [xtool](https://github.com/xtool-org/xtool) built around one rule:
**everything runs on your machine.**

- **Local Anisette.** Apple's login requires device headers called Anisette. Other
  tools fetch them from a public third-party server, which is often down. compote
  generates them locally, in under a second, by emulating Apple's own code.
- **Reliable login.** Apple's login service intermittently answers HTTP 503. compote
  retries automatically, so a login doesn't fail halfway through two-factor
  authentication.
- **Your credentials only go to Apple.**
- **Made for day-to-day work.** `compote dev` launches the app and shows its output, logs
  and crash backtraces, like Xcode's Run, over USB or Wi-Fi. `compote dev --watch` does it again
  each time you save, and `compote debug` opens lldb on the app. Project templates (app, tabs,
  widget), dev/staging/prod environments, and `compote doctor` to diagnose your setup.
- **Apple Watch, even with a free account.** watchOS refuses a free account's watch app when it
  comes through the iPhone, so compote [puts it on the watch itself](docs/commands.md#apple-watch-apps).

Read [How it works](docs/how-it-works.md) for the details, including exactly what is
downloaded and stored.

## Quick start

You need Windows 11, Linux (x86_64 or arm64) or a Mac with Apple silicon, an Apple ID, and `Xcode.xip` downloaded from
<https://developer.apple.com/download/all/?q=Xcode>.

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.ps1 | iex
```

On Linux and macOS:

```bash
curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | sh
```

Then, on each:

```bash
compote setup      # Swift, access to the iPhone, your Apple ID, the iOS SDK
compote doctor     # check that everything is ready
```

The first line installs the latest [prebuilt release](docs/installation.md#1-install-compote) for
your user only, after checking it against the release's `SHA256SUMS`.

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

compote is alpha software, written in Rust in [`rust/`](rust/). Releases up to 0.1.0 were in
Swift: that code is at the tag [`v0.1.0`](https://github.com/haksolot/compote/tree/v0.1.0/swift).
[Upgrading](docs/installation.md#upgrading-from-010) says what changes.

What was tried on a real iPhone, with iOS 27.3, and an Apple Watch, with watchOS 10.6:

- **Windows 11**: building, signing, installing, launching, logs and debugging, over USB, and in part
  over Wi-Fi. Watch apps: installing, updating, renewing and removing, over USB.
- **Linux**, on x86_64: logging in, and `compote dev` over USB, watch app included. The rest is built
  and tested there without a device, and so is arm64.
- **macOS**, on Apple silicon: built and tested without a device. Nobody has tried it on a Mac with
  an iPhone yet. On a Mac with an Intel processor, build it from source.

Not there yet: completion for iOS APIs in editors, the iOS simulator on macOS, signing with an App
Store Connect API key, and storyboards, xibs and Core Data models of Xcode projects.

The plan lives in the repository as [ank](https://github.com/haksolot/ank) tasks and
architecture decisions, in `.ank/`. With ank installed, `ank graph` shows the tasks in
order, `ank find --status open` what remains, and `ank tui` browses everything.

## Credits

- [xtool](https://github.com/xtool-org/xtool) by Kabir Oberai and contributors. Its full
  git history is in this repository's.
- [swift-anisette](https://github.com/KishanBagaria/swift-anisette) by Kishan Bagaria, ported to
  Rust in `rust/crates/compote-anisette` and `rust/crates/compote-adi`, and
  [Unicorn](https://www.unicorn-engine.org/), which the second one runs on.
- [idevice](https://github.com/jkcoxson/idevice) by Jackson Coxson, to install and launch apps,
  stream the system log, pair for Wi-Fi and read crash reports.
- [isideload](https://github.com/nab138/isideload) and
  [apple-codesign](https://github.com/indygreg/apple-platform-rs), to log in and to sign.
- [libimobiledevice](https://libimobiledevice.org/) and
  [usbmuxd](https://github.com/libimobiledevice/usbmuxd).

compote is not affiliated with or endorsed by Apple Inc. Apple, iPhone, iPad, iOS and
Xcode are trademarks of Apple Inc.

## License

compote is under the [MIT licence](LICENSE). `compote-adi`, the separate program that runs Apple's
login code, contains Unicorn and is under the [GPL version 2](rust/crates/compote-adi/COPYING), like
it; its complete source is published with each release. Each archive has the licences of all the
libraries.
