# Configuration: `compote.yml`

`compote.yml` sits at the root of your project, next to `Package.swift`. Paths are
relative to it. If there is no `compote.yml`, compote reads `xtool.yml`; if neither
exists, it uses `orgID: com.example`.

## Example

```yaml
version: 1
bundleID: com.yourname.Hello
iconPath: Resources/AppIcon.png
infoPath: Resources/Info.plist
entitlementsPath: Resources/App.entitlements
resources:
  - Resources/Assets
```

## Keys

> [!NOTE]
> For Xcode projects (`project:` pointing to an `.xcodeproj` or `.xcworkspace`), the
> app's settings come from the Xcode project: compote only reads `version`, `project`
> and `scheme`.

| Key | Type | Description |
|---|---|---|
| `version` | integer | **Required.** Schema version. Only `1` exists. |
| `bundleID` | string | The app's bundle identifier, for example `com.yourname.Hello`. Takes precedence over `orgID`. |
| `orgID` | string | Organization prefix. The bundle ID becomes `<orgID>.<product>`. Used when `bundleID` is not set. |
| `product` | string | The SwiftPM product to build as the app. Needed when the package has several library products. |
| `project` | string | Path to `Package.swift`, an `.xcodeproj` or an `.xcworkspace`. Defaults to `Package.swift`. |
| `scheme` | string | Xcode scheme to build, for Xcode projects. Overridden by `--scheme`. |
| `infoPath` | string | `Info.plist` whose keys are merged into the generated one. |
| `entitlementsPath` | string | Entitlements file to sign the app with. |
| `iconPath` | string | App icon. Must be a `.png`. Comes before the app icon of an asset catalog. |
| `displayName` | string | Name shown under the app icon (`CFBundleDisplayName`). |
| `info` | dictionary | Info.plist keys, written in YAML. Take precedence over `infoPath`. |
| `resources` | list of strings | Files or folders copied into the app bundle. Asset catalogs (`.xcassets`) are compiled, and `.metal` files too, into the app's `default.metallib`. |
| `extensions` | list | App extensions (widgets, share extensions, …). See below. |
| `environments` | dictionary | Variants of the app, such as dev and prod. See [Environments](#environments). |
| `defaultEnvironment` | string | Environment used when `--env` isn't given. |
| `skipLSP` | boolean | Don't create `.bsp/compote.json` (editor integration) automatically. |

### `extensions`

Each entry describes an app extension built from another SwiftPM product:

| Key | Type | Description |
|---|---|---|
| `product` | string | **Required.** The SwiftPM product of the extension. |
| `infoPath` | string | **Required.** The extension's `Info.plist`, including its `NSExtension` dictionary. |
| `bundleID` | string | Defaults to `<app bundle ID>.<product>`. |
| `resources` | list of strings | Files or folders copied into the extension. |
| `entitlementsPath` | string | Entitlements for the extension. |

```yaml
extensions:
  - product: HelloWidget
    infoPath: Widget/Info.plist
```

### `info`

```yaml
info:
  NSCameraUsageDescription: Scans QR codes
  ITSAppUsesNonExemptEncryption: false
  UIBackgroundModes: [audio]
```

Values can be strings, booleans, numbers, lists or dictionaries.

## Environments

Environments build variants of the same app, for example one talking to a test server
and one to production. Select one with `--env`:

```yaml
version: 1
bundleID: com.yourname.Hello
displayName: Hello

environments:
  dev:
    bundleIDSuffix: .dev          # com.yourname.Hello.dev: installs next to the main app
    displayName: Hello Dev
    iconPath: Resources/AppIcon-dev.png
    values:
      API_URL: https://dev.example.com
  prod:
    values:
      API_URL: https://api.example.com

defaultEnvironment: dev
```

```bash
compote dev --env prod
```

An environment can set:

| Key | Type | Description |
|---|---|---|
| `bundleID` | string | Replaces the app's bundle ID. |
| `bundleIDSuffix` | string | Appended to the top-level `bundleID`. Ignored when `bundleID` is set. |
| `displayName`, `iconPath`, `infoPath`, `entitlementsPath` | string | Replace the top-level value. |
| `info` | dictionary | Info.plist keys, merged over the top-level `info`. |
| `values` | dictionary of strings | Values the app reads at runtime. |

The environment's name and values are stored in the app's Info.plist under
`CompoteEnvironment`. Projects created with `compote new` include a helper to read them:

```swift
AppEnvironment.name               // "dev"
AppEnvironment.value("API_URL")   // "https://dev.example.com"
```

> [!WARNING]
> Values end up in the app bundle in plain text. Don't put secrets in them.

> [!NOTE]
> With a free Apple ID, each environment with its own bundle ID uses one of your 3
> app slots on the device and one of your 10 App IDs per week.

## Editor support

compote creates `.bsp/compote.json` so that editors using SourceKit-LSP (VS Code,
Neovim, Zed, …) get completion and diagnostics for iOS APIs. Restart the editor after
the file is created. Set `skipLSP: true` to opt out.

## Environment variables

| Variable | Effect |
|---|---|
| `COMPOTE_ANISETTE_PROVIDER` | `local` (default) generates Anisette on your machine. `omnisette` uses a remote Anisette server instead; this requires logging in again. |
| `COMPOTE_DEBUG_ERRORS` | Set to `1` to print detailed errors. |
| `COMPOTE_HTTP_PROXY` | HTTP proxy for compote's requests, as `<host>:<port>` (Linux only; macOS uses the system proxy). |
| `COMPOTE_TMPDIR` | Keeps compote's cache in `$COMPOTE_TMPDIR/sh.compote` instead of `~/.cache/compote`. |
| `COMPOTE_DEVICE_HELPER` | Path to the `compote-device` helper, if it isn't next to `compote` or in `PATH`. |
| `COMPOTE_SWIFT` | Path to a `swift` executable to use instead of the toolchain `compote setup` installs. |
| `COMPOTE_ACCEPT_MSVC_LICENSE` | Windows: set to `1` to confirm, without being asked, that you hold a Visual Studio licence (Community counts) and accept the licence terms of [Visual Studio Build Tools](https://go.microsoft.com/fwlink/?LinkId=2179911) and of the [Windows SDK](https://learn.microsoft.com/legal/windows-sdk/license). `compote setup` then downloads the MSVC C runtime and Windows SDK pieces Swift needs from Microsoft's servers, checked by SHA-256. Same as `compote setup --accept-msvc-license`; without either, a run without a terminal downloads nothing and you need Visual Studio Build Tools. |

For debugging compote itself: `COMPOTE_DEBUG_TMP`, `COMPOTE_DEV_LOG`,
`COMPOTE_DISABLE_TLS_VALIDATION`, `COMPOTE_SIGNPOST`, `COMPOTE_TOOLSET_TARBALL` and
`COMPOTE_OAM_TARBALL`.

The old `XTL_` names from xtool (`XTL_ANISETTE_PROVIDER`, `XTL_DEBUG_ERRORS`,
`XTL_HTTP_PROXY`, `XTL_TMPDIR`, …) are still read. When both are set, the
`COMPOTE_` name wins.
