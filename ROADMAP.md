# Roadmap

Two tracks run in parallel:

- **`swift/`**: the proof of concept, forked from xtool. It works today; we iterate on it fast.
- **`rust/`**: the long-term implementation. It replaces `swift/` once it covers the same
  features and is mature (like an apple 🍎).

Guiding rules: everything runs locally (no third-party servers), installation takes one
command, and every failure tells the user what to do next.

## Phase 0: working pipeline ✅

- [x] Fork xtool, keeping its git history (`swift/`)
- [x] Local Anisette via swift-anisette (xtool PR #443), vendored
- [x] Fix the swift-anisette Linux build (`pthread_setname_np`)
- [x] Retry Apple's transient 502/503/504 responses (from xtool PR #526)
- [x] Rename to `compote` (`compote.yml`, `~/.config/compote`, xtool.yml still read)
- [x] Build → sign → install a SwiftUI app on an iPhone 15 Pro (iOS 27.3) from Linux

## Phase 1: Swift POC, by priority

### Zero-config install
- [x] `scripts/install.sh`: checks prerequisites, builds, installs binary + resource bundles
- [x] `compote doctor`: Swift, usbmuxd, login, Anisette, SDK version vs device iOS,
      device trust and Developer Mode, with a fix for each problem
- [x] Honor `XDG_CONFIG_HOME` for the config directory
- [ ] Prebuilt release binaries (GitHub Actions) so users don't need to compile
- [ ] AUR package, then other distros
- [ ] Rename `XTL_*` environment variables to `COMPOTE_*` (keep the old names as aliases)
- [ ] Migrate `~/.config/xtool` automatically on first run

### Debug & logs
- [x] `compote logs`: stream the app's own logs, without framework noise
- [x] Crash reports: pulled after a crash, summarized with the crashed thread's backtrace,
      and `compote crashes`
- [ ] Symbolicate app frames that iOS leaves unsymbolicated (dSYM)
- [x] Developer disk image downloaded, personalized and mounted automatically (iOS 17+
      tunnel, in Rust with idevice)
- [ ] Cryptex variant of the disk image, for devices newer than the image's manifest
- [ ] `compote debug`: attach lldb to the app via debugserver

### Real-world projects
Already supported by the code inherited from xtool; to be tested on Linux with real projects:
- [ ] App icon, Info.plist keys and entitlements (`iconPath`, `infoPath`, `entitlementsPath`)
- [x] App extensions such as widgets (`extensions`), tested with the widget template
- [ ] Existing `.xcodeproj` / `.xcworkspace` (`project`, `scheme`)

To build:
- [x] Project templates: `compote new -t app|tabs|widget`, org ID remembered, git init
- [x] Environments (dev/staging/prod): bundle ID, name, icon, Info.plist and runtime
      values per environment, `--env`
- [x] Info.plist keys and display name directly in `compote.yml`
- [ ] Asset catalogs on Linux (`actool` replacement, see xtool #502)

### Fast dev loop
- [ ] Wi-Fi install: `--network` exists, to be tested on Linux
- [ ] Hot reload on device (`--watch` currently targets the macOS simulator only)
- [x] Launch the app after installing, with its output, logs and crashes attached
- [ ] Auto-refresh before the 7-day free-account expiry
- [ ] Incremental install (only changed files)

## Phase 2: Rust implementation

One static binary, no Swift runtime to ship. Crates to evaluate rather than rewrite:

| Need | Candidate |
|---|---|
| Device communication (usbmux, lockdown, RSD/iOS 17+ tunnels, install, debugserver) | [`idevice`](https://github.com/jkcoxson/idevice) |
| Code signing | [`apple-codesign`](https://github.com/indygreg/apple-platform-rs) (rcodesign, already used by xtool through swift-rcodesign) |
| Apple developer services (certificates, App IDs, profiles) | [`isideload`](https://docs.rs/isideload) |
| Local Anisette | port of swift-anisette on top of the `unicorn-engine` crate |
| Building | keep driving `swift build` with the Darwin SDK |

Started: `rust/crates/compote-device` already handles launching apps, the developer disk
image and crash reports on top of `idevice`; the Swift implementation calls it.

Plan: rewrite subcommand by subcommand (`devices` → `install` → `auth` → `dev`), checking
each one against the Swift implementation on a real device. Switch the default binary when
the Rust version covers Phase 1.

## Contributing back

Fixes that help everyone are also proposed upstream (xtool, swift-anisette), so the
projects don't drift apart for no reason.
