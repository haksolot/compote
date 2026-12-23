# Installation

compote runs on Linux (x86_64 and arm64). Installing it takes four steps: prerequisites,
compote itself, your Apple ID, and the iOS SDK.

## 1. Prerequisites

| Requirement | Why | Check |
|---|---|---|
| Swift 6.4 or later | compiles your apps (and compote, if you build it from source) | `swift --version` |
| Rust (stable), only to build from source | compiles `compote-device`, which talks to the device | `cargo --version` |
| `usbmuxd` (Linux, released versions) | talks to the iPhone over USB; the Rust version of compote does without it | `usbmuxd --version` |
| An Apple ID | signs your apps (a free account works) | |
| An iPhone or iPad | runs your apps | |
| About 10 GB of free disk space | iOS SDK (~2 GB) and build files | `df -h ~` |

Install Swift from <https://swift.org/install/linux>, and Rust from <https://rustup.rs>
(or your distribution's `rust` package) if you build compote from source.

On Linux, released versions need `usbmuxd`, from your distribution:

```bash
sudo pacman -S usbmuxd          # Arch, Manjaro, Omarchy
sudo apt-get install usbmuxd    # Debian, Ubuntu
sudo dnf install usbmuxd        # Fedora
```

The Rust version of compote needs nothing installed for USB: it talks to the iPhone itself, and
its first command asks you to trust this computer on the iPhone.

- On Linux, `compote setup` installs a udev rule that lets you open the iPhone (it asks for your
  password through `sudo`). If `usbmuxd` runs, compote goes through it instead.
- On Windows it goes through Apple's USB driver, which Windows Update installs when you plug an
  iPhone in. Apple Devices and iTunes are not needed; when Apple's service runs, compote goes
  through it.

`libimobiledevice` tools (`idevice_id`, `ideviceinfo`) are optional but useful to check
that the device is detected.

## 2. Install compote

```bash
curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | sh
```

The script ([`scripts/get.sh`](../scripts/get.sh)) downloads the latest release for your
architecture, checks it against the release's `SHA256SUMS` and refuses it on any mismatch,
installs it to `~/.local/lib/compote` with a `compote` link in `~/.local/bin`, and prints
the next steps. Neither Rust nor root is needed. Two variables change what it does:

```bash
curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | COMPOTE_VERSION=0.1.0 sh
curl -fsSL https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.sh | PREFIX=/opt/compote sh
```

Running it again upgrades compote in place.

### Prebuilt archive, by hand

Each [release](https://github.com/haksolot/compote/releases) has an archive for Linux
x86_64 and one for aarch64 (arm64), built on Ubuntu 22.04: they run on any distribution
with glibc 2.35 or later. An archive holds compote, `compote-device`, their resource
bundles and the libraries they need; Rust is not needed. These commands do what the script
does:

```bash
version=0.1.0
arch=$(uname -m)    # x86_64 or aarch64
base=https://github.com/haksolot/compote/releases/download/v$version
curl -fLO "$base/compote-$version-linux-$arch.tar.gz"
curl -fLO "$base/SHA256SUMS"
sha256sum --check --ignore-missing SHA256SUMS

rm -rf ~/.local/lib/compote
mkdir -p ~/.local/lib/compote ~/.local/bin
tar -xzf "compote-$version-linux-$arch.tar.gz" -C ~/.local/lib/compote --strip-components=1
ln -sfn ~/.local/lib/compote/compote ~/.local/bin/compote
```

### From source

```bash
git clone https://github.com/haksolot/compote
cd compote
./scripts/install.sh
```

The script checks the prerequisites, builds compote in release mode (10 to 20 minutes the
first time) and installs it to `~/.local/lib/compote`, with a `compote` link in
`~/.local/bin`. To install somewhere else, set `PREFIX`:

```bash
PREFIX=/opt/compote ./scripts/install.sh
```

> [!IMPORTANT]
> The `compote` binary needs what is installed next to it: `compote-device`, the
> `*.bundle` folders and, for a prebuilt archive, `lib/`. Don't copy the binary alone;
> move the whole `lib/compote` folder.

Check the installation:

```bash
compote --version
```

## 3. Log in with your Apple ID

```bash
compote auth
```

Choose a login mode:

- **Password** works with any Apple ID, including free ones. You'll enter your Apple ID,
  your password, then the two-factor code sent to your devices.
- **API Key** requires a paid Apple Developer Program membership. Create a Team Key with
  the App Manager role in App Store Connect.

Your credentials are only sent to Apple. compote generates the device headers Apple
requires ("Anisette") locally; see [How it works](how-it-works.md#local-anisette). The
first login downloads about 100 MB of runtime files, once.

> [!TIP]
> Password mode uses Apple's private login APIs, like every non-Xcode signing tool. If
> you prefer, use a secondary Apple ID.

## 4. Install the iOS SDK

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

> [!NOTE]
> `compote setup` runs steps 3 and 4 in one go.

## Check your setup

```bash
compote doctor
```

`compote doctor` checks everything above, plus your connected iPhone (trust,
Developer Mode, iOS version), and tells you how to fix what's missing.

## Next

[Create your first app](getting-started.md).
