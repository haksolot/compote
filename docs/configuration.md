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
| `iconPath` | string | App icon. Must be a `.png`. |
| `resources` | list of strings | Files or folders copied into the app bundle. |
| `extensions` | list | App extensions (widgets, share extensions, …). See below. |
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

## Editor support

compote creates `.bsp/compote.json` so that editors using SourceKit-LSP (VS Code,
Neovim, Zed, …) get completion and diagnostics for iOS APIs. Restart the editor after
the file is created. Set `skipLSP: true` to opt out.

## Environment variables

| Variable | Effect |
|---|---|
| `XTL_ANISETTE_PROVIDER` | `local` (default) generates Anisette on your machine. `omnisette` uses a remote Anisette server instead; this requires logging in again. |
| `XTL_DEBUG_ERRORS` | Set to `1` to print detailed errors. |
| `XTL_HTTP_PROXY` | HTTP proxy for compote's requests. |

These variables keep their `XTL_` prefix for now; `COMPOTE_` aliases are planned.
