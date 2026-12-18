# Getting started

This guide creates a SwiftUI app and runs it on your iPhone. It assumes you have
[installed compote](installation.md), logged in and installed the SDK.

## Create a project

```bash
compote new Hello
cd Hello
```

compote creates a Swift package:

```
Hello/
├── Package.swift
├── compote.yml              # app settings (bundle ID, icon, …)
└── Sources/Hello/
    ├── HelloApp.swift       # the @main App
    └── ContentView.swift    # your first view
```

Open `compote.yml` and replace the bundle ID with one of your own, for example
`com.yourname.Hello`. `com.example.*` IDs may be rejected by Apple.

```yaml
version: 1
bundleID: com.yourname.Hello
```

## Prepare the iPhone

1. Connect the iPhone with a USB cable and unlock it.
2. If asked, tap **Trust This Computer** and enter your passcode.
3. Check that everything is ready:

   ```bash
   compote doctor
   ```

## Build and run

```bash
compote dev
```

compote builds the app, registers the device and an App ID with your Apple account,
creates a signing certificate and provisioning profile if needed, signs the app and
installs it. The first build takes a few minutes; later builds take seconds.

> [!NOTE]
> compote prefixes the bundle ID with a team-specific marker on Apple's side, so the
> installed app's identifier looks like `XTL-<TeamID>.com.yourname.Hello`. This keeps it
> unique across Apple accounts.

## First launch on the iPhone

iOS asks for two one-time confirmations:

1. **Developer Mode.** Settings › Privacy & Security › Developer Mode → on. The iPhone
   restarts; confirm when it asks.
2. **Trust your certificate.** Settings › General › VPN & Device Management › your
   Apple ID › **Trust**.

Open the app from the Home Screen.

## Iterate

Edit `Sources/Hello/ContentView.swift`, then run `compote dev` again. Only what changed
is rebuilt, and the app is reinstalled.

> [!WARNING]
> With a free Apple ID, installed apps stop launching after **7 days**. Run `compote dev`
> again to re-sign and reinstall them.

## Going further

- Add an icon, custom `Info.plist` keys, entitlements or app extensions:
  [Configuration](configuration.md).
- Build an `.ipa` to share: `compote dev build --sign --ipa`.
- Something went wrong? See [Troubleshooting](troubleshooting.md).
