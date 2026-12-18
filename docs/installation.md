# Installation

compote runs on Linux (x86_64 and arm64). Installing it takes four steps: prerequisites,
compote itself, your Apple ID, and the iOS SDK.

## 1. Prerequisites

| Requirement | Why | Check |
|---|---|---|
| Swift 6.4 or later | compiles compote and your apps | `swift --version` |
| Rust (stable) | compiles `compote-device`, which launches apps and reads crash reports | `cargo --version` |
| `usbmuxd` | talks to the iPhone over USB | `usbmuxd --version` |
| An Apple ID | signs your apps (a free account works) | |
| An iPhone or iPad | runs your apps | |
| About 10 GB of free disk space | iOS SDK (~7 GB) and build files | `df -h ~` |

Install Swift from <https://swift.org/install/linux> and Rust from <https://rustup.rs>
(or your distribution's `rust` package). Install `usbmuxd` from your distribution:

```bash
sudo pacman -S usbmuxd          # Arch, Manjaro, Omarchy
sudo apt-get install usbmuxd    # Debian, Ubuntu
sudo dnf install usbmuxd        # Fedora
```

`libimobiledevice` tools (`idevice_id`, `ideviceinfo`) are optional but useful to check
that the device is detected.

## 2. Install compote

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
> The `compote` binary needs the `*.bundle` folders and `compote-device` installed next
> to it. Don't copy the binary alone; use the script, or copy the whole `lib/compote`
> folder.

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

   Add `--slim` to use less disk space; a slim SDK can't be updated in place.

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
