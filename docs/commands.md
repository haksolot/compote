# Commands

Run `compote help <command>` for the full help of any command.

## Setup

| Command | Description |
|---|---|
| `compote doctor` | Check the toolchain, usbmuxd, login, SDK and connected devices, and explain how to fix problems. |
| `compote setup` | Log in and install the SDK, whichever is missing. |
| `compote auth` | Log in to Apple Developer Services (`login` is the default subcommand). |
| `compote auth status` | Show the logged-in Apple ID, team and token expiry. |
| `compote auth logout` | Log out. |
| `compote sdk install <Xcode.xip>` | Extract and install the iOS SDK. `--slim` uses less space. |
| `compote sdk status` | Show the installed SDK. |
| `compote sdk update` / `remove` | Update or remove the SDK. |

`compote doctor` exits with status 1 when something must be fixed, so you can use it in
scripts. `--no-devices` skips the device checks. Checking a device that doesn't trust
this computer yet makes the iPhone ask you to trust it.

`compote auth login` accepts `--username`, `--password` and `--mode key|password` for
scripted logins. Avoid `--password` on shared machines: it ends up in your shell history.

## Development

| Command | Description |
|---|---|
| `compote new [name]` | Create a SwiftUI app project. Runs `compote setup` first unless `--skip-setup`. |
| `compote dev` | Build, sign and install the app on a device (same as `compote dev run`). Open it from the Home Screen. |
| `compote dev build` | Build only. `--sign` signs, `--ipa` produces an `.ipa`, `-c release` builds in release mode. |
| `compote dev generate-xcode-project` | Generate an Xcode project for the package. |

Useful `compote dev run` options:

| Option | Description |
|---|---|
| `-c, --configuration debug\|release` | Build configuration (default: `debug`). |
| `-u, --udid <udid>` | Target a specific device when several are connected. |
| `--usb` / `--network` / `--all` | Look for devices over USB, Wi-Fi, or both (default). |
| `--scheme <scheme>` | Xcode scheme, for Xcode projects. |
| `-v, --verbose` | Verbose build output. |

Build output goes to the `compote/` folder of your project (add it to `.gitignore`).

## Devices

| Command | Description |
|---|---|
| `compote devices` | List connected devices. Waits for one unless `--no-wait`. |
| `compote install <path>` | Install an `.app` or `.ipa`. |
| `compote launch <bundle-id> [args…]` | Launch an installed app. |
| `compote uninstall <bundle-id>` | Uninstall an app. |

All device commands accept `--udid`, `--usb`, `--network` and `--all`.

## Apple Developer Services

`compote ds` talks to Apple's developer services directly: certificates, App IDs,
devices and provisioning profiles. `compote ds anisette` prints freshly generated
Anisette headers, which is a quick way to check that local Anisette works.
