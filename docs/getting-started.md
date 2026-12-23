# Getting started

This guide creates a SwiftUI app and runs it on your iPhone. It assumes you have
[installed compote](installation.md), logged in and installed the SDK.

## Create a project

```bash
compote new Hello
cd Hello
```

The first time, compote asks for your organization ID: a reverse-DNS prefix that you
own, such as `com.yourname`. The app's bundle ID becomes `com.yourname.Hello`. compote
remembers it for your next projects; pass `--org-id` to use another one.

compote creates a Swift package and a git repository:

```
Hello/
├── Package.swift
├── compote.yml              # app settings (bundle ID, icon, environments, …)
├── README.md
└── Sources/Hello/
    ├── HelloApp.swift       # the @main App
    ├── ContentView.swift    # your first view
    └── AppEnvironment.swift # reads the values of the selected environment
```

Other templates: `-t tabs` (tab bar, list with navigation, settings) and `-t widget`
(app and home screen widget).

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
creates a signing certificate and provisioning profile if needed, signs the app, installs
it and launches it. The first build takes a few minutes; later builds take seconds.

compote then follows the app: what it prints, what it logs and, if it crashes, where.
Press Ctrl-C to stop; the app keeps running.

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

Then run `compote dev` again: the app launches. Until both are done, iOS refuses to
launch it.

## Iterate

Edit `Sources/Hello/ContentView.swift`, then run `compote dev` again. Only what changed
is rebuilt, and the app is reinstalled.

The template's `ContentView` logs with `Logger`: your messages appear as you tap. To
follow an app that is already running, use `compote logs`; to see its last crash,
`compote crashes`.

> [!WARNING]
> With a free Apple ID, installed apps stop launching after **7 days**. Run `compote dev`
> again to re-sign and reinstall them, or let
> [`compote refresh`](commands.md#refreshing-apps) do it.

## Going further

- Add an icon, custom `Info.plist` keys, entitlements or app extensions:
  [Configuration](configuration.md).
- Build dev and prod variants of the app: [Environments](configuration.md#environments).
- Build an `.ipa` to share: `compote dev build --sign --ipa`.
- Something went wrong? See [Troubleshooting](troubleshooting.md).
