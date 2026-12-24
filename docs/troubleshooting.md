# Troubleshooting

Start with `compote doctor`: it checks your setup and connected devices and suggests a
fix for each problem. Run any command with `XTL_DEBUG_ERRORS=1` for more detailed
errors.

## The iPhone isn't found over USB, or is busy

compote talks to the iPhone itself, without usbmuxd or Apple Devices.

- Linux: "you may not use this device over USB" means the udev rule is missing. Run
  `compote setup`, which installs `/etc/udev/rules.d/70-compote.rules`.
- Windows: `compote doctor` says whether Apple's USB driver is installed. Windows Update delivers it: look
  in Settings > Windows Update > Advanced options > Optional updates with the iPhone plugged in.
- Windows: the first command after a while takes up to 5 seconds longer: Apple's driver only checks now
  and then whether a program wants the iPhone.
- "another compote command is using this device over USB": one command at a time can use the
  cable. Stop the other one (`compote dev --watch`, `compote logs`), or use `--network`.
- compote's pairing record is `devices/<UDID>/usb-pairing.plist` in its config directory
  (`~/.config/compote`, `%APPDATA%\compote` on Windows). Delete it to
  be asked to trust this computer again.

## Installation

### `Fatal error: unable to find bundle named swift-anisette_Anisette`

The `compote` binary was copied without its resource bundles. Reinstall with the
[one-line installer](installation.md#2-install-compote) or `./scripts/install.sh`, or
copy the whole `lib/compote` folder, `*.bundle` folders included.

### `cannot find 'pthread_setname_np' in scope` while building

You're building an unpatched swift-anisette. compote vendors a fixed copy in
`swift/Vendor/swift-anisette`; build from this repository.

## Login

### `POST https://gsa.apple.com/grandslam/GsService2 failed: HTTP 503`

Apple's login service is having trouble. compote already retries six times; if it still
fails, wait a few minutes and run `compote auth` again.

### `-29004`, "possible environment mismatch"

Apple refused the Mac that compote says it is, before checking the password. Since December 2026
it refuses some Mac models, those that can't run the macOS they claim among them. compote used to
be one: update it, then run `compote auth login` again. If a current compote is refused too, wait
a few hours before the next try, as repeated failures may lock your Apple ID. A login that was
saved before is kept.

### `HTTP 502 Bad Gateway` from an Anisette server

You're using a remote Anisette server (`XTL_ANISETTE_PROVIDER=omnisette`). Unset the
variable to generate Anisette locally, then run `compote auth` again.

### `Your saved login was created with a different Anisette provider`

The login was made with another Anisette provider. Run `compote auth` again.

## Device

### `Waiting for a device...` never ends

Over USB:

- Unlock the iPhone and check the cable (some cables only charge).
- If you use `usbmuxd`, check that it runs: `systemctl status usbmuxd`. It usually starts when a device
  is plugged in.
- Check detection outside compote: `idevice_id -l`.
- If the iPhone asked whether to trust this computer, tap **Trust** and try again.
- If `lsusb` lists the iPhone (`Apple, Inc. iPhone`) but `idevice_id -l` and compote
  don't, usbmuxd may have dropped it: see [the next section](#lsusb-shows-the-iphone-but-compote-doesnt).

Over Wi-Fi:

- Check that the iPhone was paired once over USB: `compote wifi status`. If not, plug it
  in and run `compote wifi enable`.
- Check that the computer and the iPhone are on the same network. Guest networks and some
  office networks isolate devices from each other.
- Unlock the iPhone: iOS stops answering mDNS while it sleeps. compote then tries the
  last address the iPhone answered at, which works as long as it hasn't changed.
- If the network blocks mDNS (multicast), give the address: `compote dev --host
  192.168.1.18`. The iPhone shows it in Settings › Wi-Fi › ⓘ next to the network.
- A firewall on the computer must allow incoming mDNS (UDP port 5353).

### `lsusb` shows the iPhone but compote doesn't

The cable and the iPhone are fine: the kernel sees the device (`lsusb` lists
`Apple, Inc. iPhone`), but `idevice_id -l` prints nothing and compote keeps waiting or
`compote doctor` reports no device. usbmuxd, the service every iPhone tool on Linux goes
through, has stopped talking to it. This happens when a USB transfer stalls: usbmuxd gives
up on the device and doesn't pick it up again while it stays plugged in. Its log then
has a line containing `RX transfer stalled`:

```bash
journalctl -u usbmuxd -b | grep -i 'transfer stalled'
```

Either of these brings the device back:

- Unplug the iPhone and plug it in again.
- Restart usbmuxd, without touching the cable:

  ```bash
  sudo systemctl restart usbmuxd
  ```

Then check with `idevice_id -l` that the device is listed again. If it comes back often,
try another cable or USB port, preferably one directly on the computer rather than on a
hub.

### `Device is password protected`

Unlock the iPhone and run the command again.

### The app is installed but won't open

- **Untrusted Developer**: Settings › General › VPN & Device Management › your Apple ID ›
  **Trust**.
- **Developer Mode required**: Settings › Privacy & Security › Developer Mode → on, then
  restart.
- **The app opened before but not anymore**: with a free Apple ID, apps expire after
  7 days. Run `compote dev` again, or [`compote refresh`](commands.md#refreshing-apps).

### The app installs but doesn't launch

- **Device locked**: unlock the iPhone; iOS doesn't launch apps from a computer while it
  is locked.
- **Developer Mode** and **Untrusted Developer**: see above.
- **`can't open a CoreDevice tunnel`**: the device runs iOS older than 17.4. Update it, or
  use `compote dev --no-launch` and open the app from the Home Screen.
- **`compote-device not found`**: reinstall with the
  [one-line installer](installation.md#2-install-compote), or `./scripts/install.sh` (needs Rust).

## Apple account limits

A free Apple ID is enough to run your apps on your devices, within Apple's limits, which are
the same with Xcode:

- **10 new App IDs in 7 days.** An app takes one, each of its extensions another, and
  its watch app one more. Past that, Apple answers error 9120. compote then offers to sign the app under an App ID it made
  before: see [App IDs of a free account](commands.md#app-ids-of-a-free-account).
- **3 apps on a device**, all tools together; extensions don't count. Past that, iOS refuses
  to install. Remove one with `compote uninstall <bundle ID>`, which deletes its data.
- **7 days per signature.** The app then stops launching: run `compote dev` or
  `compote install` again, or let [`compote refresh`](commands.md#refreshing-apps) do it
  before.

A paid Apple Developer account goes well beyond them.
