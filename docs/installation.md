# Installation

compote runs on Windows 11 (x86_64), Linux (x86_64 and arm64) and macOS (Apple silicon). Install it, then let
`compote setup` do the rest: Swift, access to the iPhone, your Apple ID and the iOS SDK.

You need:

- an Apple ID (a free account works) and an iPhone or iPad;
- `Xcode.xip`, which you download from Apple in a browser (see [below](#the-ios-sdk));
- about 15 GB of free disk space: Swift (4 GB, 5 while it unpacks), the iOS SDK (2 GB), `Xcode.xip`
  while it is read, and your builds.

## 1. Install compote

### Windows

In PowerShell:

```powershell
irm https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.ps1 | iex
```

The script ([`scripts/get.ps1`](../scripts/get.ps1)) downloads the latest release, checks it against
the release's `SHA256SUMS` and refuses it on any mismatch, installs it to
`%LOCALAPPDATA%\Programs\compote`, and adds that folder to your `PATH`. It needs no administrator
rights. These variables change what it does:

```powershell
$env:COMPOTE_VERSION = '0.2.0'            # this version instead of the latest
$env:COMPOTE_INSTALL_DIR = 'D:\compote'   # this folder instead
$env:COMPOTE_NO_PATH = '1'                # leave PATH alone
```

### Linux

```bash
curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | sh
```

The script ([`scripts/get.sh`](../scripts/get.sh)) downloads the latest release for your processor,
checks it against the release's `SHA256SUMS` and refuses it on any mismatch, and installs it to
`~/.local/lib/compote`, with a `compote` link in `~/.local/bin`. It needs no root. Two variables
change what it does:

```bash
curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | COMPOTE_VERSION=0.2.0 sh
curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | PREFIX=/opt/compote sh
```

### macOS

> [!NOTE]
> Nobody has tried compote on a Mac with an iPhone yet: it is only built and tested there without a
> device.

The command is that of Linux, and so are the folders and the variables:

```bash
curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | sh
```

The programs are for Macs with Apple silicon, and are built for macOS 11 or later; Swift, which you
install yourself, may ask for a newer one. There is no archive for Intel processors:
[build from source](#from-source).

compote is not notarised by Apple. That stops nothing here: macOS checks files that a browser marks
as downloaded, and `curl` doesn't mark them. For an archive downloaded with a browser, see
[By hand](#by-hand).

### Upgrading and removing

Run the same command again to upgrade: the former version is replaced whole, and your login, SDK
and paired devices are kept. To remove compote:

```powershell
$env:COMPOTE_UNINSTALL = '1'; irm https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.ps1 | iex
```

```bash
curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | COMPOTE_UNINSTALL=1 sh
```

This leaves your login, SDK and downloads, and says in which folders they are.

### Upgrading from 0.1.0

0.1.0 was written in Swift; what follows it is in Rust. The commands are the same, and your
projects, SDK and devices paired for Wi-Fi are used as they are. What changes:

- **Log in again**, with `compote auth login`: the saved login is tied to the former version.
- `usbmuxd` is no longer needed. When it runs, compote goes through it.
- An App Store Connect API key is saved but doesn't sign apps yet: log in with your Apple ID.
- `dev build-server`, which gave editors completion for iOS APIs, and
  `dev --simulator`, on macOS, are not there yet. They say so.
- `COMPOTE_HTTP_PROXY` is no longer read: set `HTTPS_PROXY`, as `http://host:port`.

### By hand

Each [release](https://github.com/haksolot/compote/releases) has an archive for Windows x86_64, one
for Linux x86_64, one for Linux aarch64 (arm64) and one for macOS aarch64 (Apple silicon), and their
`SHA256SUMS`. The Linux ones run on
any distribution with glibc 2.35 or later, such as Ubuntu 22.04. An archive holds `compote`,
`compote-adi`, which it needs to log in to Apple and to sign, `compote-device`, which
`compote doctor` uses to look at the iPhone, and the licences. Unpack it where you like, and keep the
three programs together. `compote-adi-<version>-source.tar.gz` is the source of `compote-adi`, which
its licence, the GPL version 2, asks for: you don't need it.

The programs are not signed with a certificate. For an archive downloaded with a browser, Windows may
show a SmartScreen warning, and macOS refuses to run them: it says that Apple can't check them for
malicious software. If you trust the archive, having checked it against `SHA256SUMS`, Apple's way to
allow a program is:

1. Run it once, and choose **Done** in the warning.
2. In System Settings, open **Privacy & Security**, scroll down to **Security** and click **Open
   Anyway**. The button is there for about an hour. Confirm with your password.
3. Run it again, and click **Open**.

Do it for each of the three programs, `compote-adi` and `compote-device` included. Apple explains it
in [Safely open apps on your Mac](https://support.apple.com/en-us/102445). `get.sh` avoids it, and
never takes that mark off a file by itself.

### From source

Building takes [Rust](https://rustup.rs), CMake, a C++ compiler and libclang. On Debian and Ubuntu:
`sudo apt install g++ cmake libclang-dev`. On Windows: Visual Studio 2022 or its Build Tools, with
C++, and `LIBCLANG_PATH` set to the folder of `libclang.dll`.

```bash
git clone https://github.com/haksolot/compote
cd compote
./scripts/install.sh        # Linux and macOS
.\scripts\install.ps1       # Windows, in PowerShell
```

They install to the same places as the prebuilt release, and take the same variables.

## 2. Set it up

```bash
compote setup
```

It does what is missing, in this order. You can also do each step by itself.

### Access to the iPhone

- **Linux**: it installs a udev rule that lets you open the iPhone, and asks for your password
  through `sudo`.
- **Windows**: compote goes through Apple's USB driver, which Windows Update installs when you plug
  an iPhone in. Apple Devices and iTunes are not needed.
- **macOS**: nothing to do.

The first command that reaches the iPhone asks you, on its screen, to trust this computer.

### Swift

compote downloads Swift 6.4.4 from swift.org, checks it, and keeps it in its own folder: nothing else
on the computer uses it. That is so even when you have a Swift already, which stays as it is: to build
with yours, set `COMPOTE_SWIFT` to the path of its `swift` first.

- **Windows**: about 1.3 GB to download. Swift also needs Microsoft's C runtime and Windows SDK files. compote
  offers to download them (about 113 MB) if you confirm that you hold a Visual Studio licence, the
  free Community one included. Otherwise, install Visual Studio Build Tools yourself. Extracting the
  SDK also needs Developer Mode, in the Settings of Windows.
- **Linux**: about 1.1 GB to download, for Ubuntu 22.04, 24.04 and 26.04, Debian 12 and 13, Fedora 41, Amazon
  Linux 2023 and Red Hat 9 and 10. On another distribution, such as Arch, install Swift 6.4 or later
  yourself and put it on the `PATH`, or name it in `COMPOTE_SWIFT`. On Debian, install `libncurses6`
  too.
- **macOS**: install Swift 6.4 or later yourself, from [swift.org](https://swift.org/install/macos) or
  with Xcode. Apps with Metal shaders also need Xcode, for Apple's Metal compiler. The rest needs
  neither: logging in, devices, logs, and installing an app that is already built.

### Your Apple ID

```bash
compote auth login
```

Log in with the **password** mode: your Apple ID, your password, then the two-factor code sent to
your devices. A free account works. The API key mode, for paid accounts, saves an App Store Connect
key, but compote doesn't sign with it yet.

Your credentials are only sent to Apple. compote generates the device headers Apple requires
("Anisette") on your computer; see [How it works](how-it-works.md#local-anisette). The first login
downloads about 215 MB from Apple, once.

> [!TIP]
> Password mode uses Apple's private login APIs, like every signing tool but Xcode. If you prefer,
> use a secondary Apple ID.

### The iOS SDK

The iOS SDK ships only inside Xcode, so compote extracts it from `Xcode.xip`.

1. Download `Xcode.xip` in your browser from
   <https://developer.apple.com/download/all/?q=Xcode> (sign in with your Apple ID).
   Pick a stable release, not a beta. Ideally its version matches your iPhone's iOS
   version.
2. Install the SDK:

   ```bash
   compote sdk install ~/Downloads/Xcode_27.3.xip
   ```

   It takes 1.9 GB for Xcode 27.3, with the watchOS SDK that Apple Watch apps need. Add `--full` to keep all of Xcode's developer files
   (6.9 GB), which `compote sdk update` needs. An extracted `Xcode.app` or a `darwin.xtoolsdk` made by
   `compote sdk build` works too.

You can delete `Xcode.xip` afterwards. Check the result with `compote sdk status`.

## 3. Check your setup

```bash
compote doctor
```

`compote doctor` checks everything above, plus your connected iPhone (trust,
Developer Mode, iOS version), and tells you how to fix what's missing.

## Next

[Create your first app](getting-started.md).
