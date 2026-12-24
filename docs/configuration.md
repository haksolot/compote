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
| `watch` | dictionary | The app's Apple Watch app. See [`watch`](#watch). |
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

### `watch`

An app can carry one Apple Watch app, built from another SwiftPM product:

| Key | Type | Description |
|---|---|---|
| `product` | string | **Required.** The SwiftPM product of the watch app. |
| `infoPath` | string | The watch app's `Info.plist`. compote fills `WKApplication`, `CFBundleIdentifier` and `WKCompanionAppBundleIdentifier` (`WKWatchOnly` for a watch-only app); values given here win over the generated ones. |
| `bundleID` | string | Defaults to `<app bundle ID>.watchkitapp`. Must start with the app's bundle ID followed by a dot. |
| `displayName` | string | Defaults to the app's `displayName`. |
| `iconPath` | string | Watch icon. Not supported yet: compote refuses it, and a watch app is built without an icon. |
| `resources` | list of strings | Files or folders copied into the watch app. |
| `entitlementsPath` | string | Entitlements for the watch app. |
| `deploymentTarget` | string | Minimum watchOS version, such as `10.0`. Defaults to the `.watchOS` version of `Package.swift`, or to the lowest version the SDK supports (9.0 for Xcode 27.3) when it declares none. |
| `watchOnly` | boolean | `true` for a watch app without an iOS app. compote generates the iOS container it ships in, and `product` can be left out at the top level. |

```yaml
watch:
  product: HelloWatch
  infoPath: Watch/Info.plist
  deploymentTarget: 10.0
```

- `compote dev build` builds the watch app for `arm64_32` and `arm64` and puts it in
  `<App>.app/Watch/<product>.app`. The `arm64` half needs watchOS 26 whatever the
  `deploymentTarget`; watches with an older watchOS run the `arm64_32` one.
- A `deploymentTarget` lower than the `.watchOS(...)` of `Package.swift` is refused.
- An environment's `bundleIDSuffix` goes after the app's part of both bundle IDs:
  `com.yourname.Hello.watch` becomes `com.yourname.Hello.dev.watch`.
- `extensions` are always iOS extensions.
- The watchOS SDK comes with `compote sdk install`. If yours was installed before compote
  kept it, install it again; `compote doctor` tells.

> [!NOTE]
> compote builds watch apps but doesn't sign them for a watch yet: `compote dev` and
> `compote dev build --sign` refuse a project with `watch`. Asset catalogs and `.metal` files
> of the watch app are refused too, because compote only compiles them for iOS.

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
