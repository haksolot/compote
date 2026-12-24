# Commands

Run `compote help <command>` for the full help of any command.

## Setup

| Command | Description |
|---|---|
| `compote doctor` | Check the toolchain, USB access to devices, login, SDK and connected devices, and explain how to fix problems. |
| `compote setup` | Install compote's Swift toolchain (Linux, Windows), log in and install the SDK, whichever is missing. On Windows it offers to fetch Microsoft's C runtime and Windows SDK pieces from Microsoft; `--accept-msvc-license` confirms without asking. |
| `compote setup --airdrop` | Linux: install the helper that lends the Wi-Fi card to AirDrop, after asking. No card is known to work yet, so for now it says why and installs nothing. See [how it works](how-it-works.md#airdrop-and-the-wi-fi-card-linux). |
| `compote auth` | Log in to Apple Developer Services (`login` is the default subcommand). |
| `compote auth status` | Show the logged-in Apple ID, team and token expiry. |
| `compote auth logout` | Log out. `--reset-2fa` (`-r`) also forgets the device compote presents to Apple, so the next login asks for a two-factor code again. |
| `compote sdk install <path>` | Install the iOS and watchOS SDKs from `Xcode.xip`, an extracted `Xcode.app` or a `darwin.xtoolsdk`. By default it keeps only what builds need (1.9 GB for Xcode 27.3, 0.2 GB of it for watchOS); `--full` keeps all of Xcode's developer files (6.9 GB), so that `sdk update` works. `--dry-run` reports what would be installed, writing nothing. The former SDK stays in place until the new one is complete. |
| `compote sdk build <Xcode.xip or Xcode.app> <directory>` | Write a slim `darwin.xtoolsdk` in the directory, to install on other computers. `--arch x86_64` or `arm64` builds it for computers with another processor than this one. |
| `compote sdk status` | Show the installed SDK. |
| `compote sdk update` | Give the installed SDK the tools of this version of compote, without Xcode.xip. Only an SDK installed with `--full` can be updated: install the default one again. |
| `compote sdk remove` | Remove the SDK. |
| `compote metal-toolchain install <installer.exe>` | Install Apple's Metal compiler, for apps with `.metal` shaders (Linux, Windows). See [Metal shaders](how-it-works.md#metal-shaders). |
| `compote metal-toolchain status` / `uninstall` | Show it, or remove the copy that compote installed. |

`compote doctor` exits with status 1 when something must be fixed, so you can use it in
scripts. `--no-devices` skips the device checks. Checking a device that doesn't trust
this computer yet makes the iPhone ask you to trust it.

`compote auth login` accepts `--username` (`-u`), `--password` (`-p`) and `--mode key|password`
(`-m`) for scripted logins; without `--mode` it asks which one. Avoid `--password` on shared
machines: it ends up in your shell history. `--mode key` saves an App Store Connect API key
(key ID, issuer ID and the `.p8` file); compote saves it but signs only with an
Apple ID login for now.

## Development

| Command | Description |
|---|---|
| `compote new [name]` | Create an app project from a template. See [Creating a project](#creating-a-project). |
| `compote dev` | Build, sign, install and launch the app, then follow its output, logs and crash report (same as `compote dev run`). See [Running the app](#running-the-app). |
| `compote dev build` | Build only. `--sign` (`-s`) signs with your Apple ID for the devices your team has registered, `--ipa` (`-i`) produces `compote/<App>.ipa` (with `Payload/<App>.app`) in place of the `.app`, `-c release` builds in release mode. |
| `compote dev generate-xcode-project` | Generate an Xcode project for the package. |
| `compote logs [app]` | Stream an app's logs from the device. See [Logs](#logs). |

Useful `compote dev run` options:

| Option | Description |
|---|---|
| `-c, --configuration debug\|release` | Build configuration (default: `debug`). |
| `-u, --udid <udid>` | Target a specific device when several are connected. |
| `--usb` / `--network` / `--all` | Reach the device with its cable, over [Wi-Fi](#wi-fi), or with the cable if plugged in and else over Wi-Fi (default). |
| `--host <address>` | Reach the device over Wi-Fi at this address instead of looking for it on the network. See [Wi-Fi](#wi-fi). |
| `--env <name>` | Build an [environment](configuration.md#environments) from `compote.yml`. |
| `--no-launch` | Install without launching. |
| `--disable-console` | Launch without following the app. |
| `--frameworks` | Also show what system frameworks (UIKit, …) log inside the app. |
| `-w, --watch` | Rebuild, reinstall and relaunch the app each time you save a file of the project. See [Watching for changes](#watching-for-changes). |
| `--trust-watch` | Let compote write its trust record on the Apple Watch without asking here. See [A watch app with a free account](#a-watch-app-with-a-free-account). |
| `--scheme <scheme>` | Xcode scheme, for Xcode projects. |
| `--app-id <App ID>` | Sign the app under an App ID that compote made before for another app. See [App IDs of a free account](#app-ids-of-a-free-account). |
| `-v, --verbose` | Verbose build output. |

Build output goes to the `compote/` folder of your project (add it to `.gitignore`).

### Running the app

`compote dev` installs the app, launches it and stays attached to it, like Xcode's Run:

```
Launching Hello. Press Ctrl-C to stop following it; the app keeps running.
print() : Hello démarre
21:25:18 Hello[14430] notice Hello est lancée
21:25:23 Hello[14430] notice Bouton tapé 1 fois
Je vais planter…
Swift/ContiguousArrayBuffer.swift:695: Fatal error: Index out of range
Hello exited.
Hello crashed: EXC_BREAKPOINT (SIGTRAP)
Termination: Trace/BPT trap: 5
Thread 0:
   0 libswiftCore.dylib closure #1 in closure #1 in _assertionFailure(_:_:file:line:flags:) + 388
   1 libswiftCore.dylib _assertionFailure(_:_:file:line:flags:) + 228
   2 libswiftCore.dylib Array._checkSubscript(_:wasNativeTypeChecked:) + 156
   3 libswiftCore.dylib Array.subscript.getter + 88
>  4 Hello              closure #2 in closure #1 in ContentView.body.getter + 372
   5 SwiftUI            <deduplicated_symbol> + 32
   …
Full report: compote/crashes/Hello-2026-12-18-212526.ips
```

- The app's standard output and error appear as is: `print()` output and Swift runtime
  errors such as `Fatal error: Index out of range`.
- Its log messages (`Logger`, `os_log`, `NSLog`) appear with their time and level.
- If the app crashes, compote shows the exception and the crashed thread's backtrace, and
  saves the full report in `compote/crashes/`. Frames of your app are marked with `>`.
- Ctrl-C stops following the app; it keeps running on the device.

The device must be unlocked to launch an app. The first launch downloads Apple's developer
disk image (17 MB) and mounts it on the device, which iOS requires to launch apps from a
computer; see [How it works](how-it-works.md#launching-apps).

### Devices compote doesn't know

Before it mounts that image on a device it has never worked with, compote names the device
and asks: someone else's iPhone may be the only one plugged in.

```
compote has never worked with "Zoé's iPhone" (USB, udid: 00008030-001A2B3C4D5E802E).
This mounts Apple's developer disk image on it, until it restarts. Continue? [y/N]
```

- This holds for every command that mounts the image: `compote dev`, `compote launch`,
  `compote debug`, `compote fetch`, `compote-device ddi-mount`, `launch` and `mirror-stream`, and
  `compote-mirror`. `compote dev` asks before it installs the app.
- compote asks once per device, and doesn't ask about one you name with `--udid`, one paired
  for [Wi-Fi](#wi-fi), or, except to mirror it, one that already has the image mounted.
- Anything but `y` or `yes` is a no: the command fails and mounts nothing.
- Without a terminal to ask on, in a script for instance, the command fails and gives the
  `--udid` option to pass.
- What you agreed to is remembered on this computer only, as an empty file `used` in the
  device's folder of [compote's config directory](how-it-works.md#what-compote-stores).
  Delete it to be asked again.

### Mirroring the screen

`compote-mirror` shows the device's screen in a window and drives it with the mouse and the
keyboard. It is a program of its own, not in the releases yet: build it with
`cargo build --release -p compote-mirror -p compote-device` in `rust/`. It needs FFmpeg.

The window's title starts with the device's name, then gives the picture's size and
orientation: `Zoé's iPhone — compote mirror — 1184×2560 portrait`.

Because it shows the screen and sends touches, `compote-mirror` asks about a
[device compote doesn't know](#devices-compote-doesnt-know) even when the disk image is
already mounted. It asks in the terminal, before the window opens. `--udid`, `--wifi` and
`--host` choose the device; `compote-mirror --help` lists the other options and the
shortcuts.

### Watching for changes

`compote dev --watch` builds, installs and launches the app like `compote dev`, then stays:
each time you save a file of the project, it builds the app again, installs it on the
device and relaunches it, over USB or [Wi-Fi](#wi-fi).

```
Launching WinTest. Watching for changes; press Ctrl-C to stop (the app keeps running).
WATCH-MARK v3
21:10:02 WinTest[28246] notice ContentView appeared

Changed: Sources/WinTest/WinTestApp.swift
Building for debugging...
error: input file '.../Sources/WinTest/WinTestApp.swift' was modified during the build

Changed: Sources/WinTest/WinTestApp.swift during the build: building again.
Building for debugging...
Build complete! (1.59s)
Signing .../compote/WinTest.app...
Installed.
Launching WinTest. Watching for changes; press Ctrl-C to stop (the app keeps running).
WATCH-MARK v5
21:11:40 WinTest[28252] notice ContentView appeared
```

- The running app's output, logs and crash report stay on screen while the new build runs,
  and through a failed one.
- Saves made while a build runs don't install an app already out of date: once the build
  ends, compote builds once more with all of them.
- A failed build prints the compiler's errors and waits for your next save; the app already
  on the device keeps running.
- Every file of the project counts, except `compote/` (build output), hidden files and
  folders (`.build`, `.git`, …) and editors' backup and swap files.
- compote asks Apple for the certificate and profile once, at the first install, and signs
  every rebuild with them. If an error reaches the device (locked, out of reach), compote
  says so and tries again at the next save.
- Ctrl-C stops watching; the app keeps running on the device.

Changes are seen through the operating system's own file notifications (inotify on Linux,
ReadDirectoryChangesW on Windows, FSEvents on macOS), with nothing to install.

### Debugging

`compote debug` builds the project, installs it, launches it stopped before its first
instruction, and opens the lldb of the Swift toolchain on it, over USB or [Wi-Fi](#wi-fi):

```console
$ compote debug
(lldb) breakpoint set --file ContentView.swift --line 26
(lldb) continue
(lldb) frame variable        # the variables of the function
(lldb) expression -- pot.fruits.count   # any Swift code; po prints an object
(lldb) bt                    # where it was called from
(lldb) next                  # the next line; step enters the function, finish leaves it
(lldb) continue
```

| Command | What it debugs |
|---|---|
| `compote debug` | The project in the current directory, built and installed first. |
| `compote debug <app>` | An installed app, restarted. |
| `compote debug --attach [app]` | The app that is running, not restarted. |

| Option | Description |
|---|---|
| `--executable <path>` | The executable or `.app` built on this computer, for the source lines. By default, the one in `compote/` when it is this app. |
| `-o, --one-line <command>` | Run an lldb command once the app is stopped. Can be repeated. |
| `-O, --one-line-before-file <command>` | Run an lldb command before it reaches the app, such as `settings set`. |
| `-s, --source <file>` | Run the lldb commands of a file, before those of `-o`. |
| `-b, --batch` | Quit after these commands. |
| `-k, --one-line-on-crash <command>` | With `--batch`, run an lldb command if the app crashes, such as `bt`: those of `-o` stop there. Can be repeated. |
| `-- args…` | Arguments for the app. |

It also takes `--configuration`, `--env`, `--scheme` and `--scripts`, as `compote dev` does.

- Ctrl-C stops the app where it is, and gives the prompt back. `kill` closes the app.
- **`quit` leaves the app running**, without the debugger. Nothing is left running on the computer.
- A crash stops in lldb, on the line that crashed: `bt` shows how the app got there.
- What the app prints is shown in lldb, except with `--attach`: it only goes to who launched the app. `compote logs` shows the messages of Logger and `os_log`.
- The device must be unlocked, with Developer Mode on, and the app signed for development, as compote signs them. **iOS lets no debugger attach to an app from the App Store.**
- lldb finds the source lines through the object files of the build, in `compote/.compote-tmp`: keep them, and build again if you change the sources.
- `expression` and `po` compile Swift against the installed Darwin SDK, with the modules the build of the app left in `compote/.compote-tmp` or compote's cache. The first one takes longer. Without that build, lldb compiles the SDK's modules itself, which takes minutes.
- The first session with a version of iOS takes longer: lldb has no copy of iOS's libraries, and reads their symbols from the device's memory. compote keeps what it read for the next sessions, in `debug` in its cache directory: `%LOCALAPPDATA%\sh.compote` on Windows, `~/.cache/compote` on Linux, `~/Library/Caches/sh.compote` on macOS.
  - There is a file for each of the last three versions of iOS, of 1 GiB at most, and lldb's own index of the symbols in `index`. The index also has the names of your app's functions; nothing of its data is kept.
  - To remove it all, delete the `debug` directory while no debugger runs. The next session fills it again.
- The debugger's port is only open on 127.0.0.1, until lldb is connected. compote hangs up on any other program that connects to it, on Windows and Linux; on macOS it takes the first that comes.

#### In VS Code and other editors

With `--dap`, compote is a debug adapter: the editor starts it, and it builds, installs and
launches the app before it hands over to the toolchain's lldb-dap. In VS Code, install the
[LLDB DAP](https://marketplace.visualstudio.com/items?itemName=llvm-vs-code-extensions.lldb-dap)
extension and write `.vscode/launch.json`:

```json
{
  "version": "0.2.0",
  "configurations": [
    {
      "name": "Debug on the iPhone",
      "type": "lldb-dap",
      "request": "attach",
      "debugAdapterExecutable": "/home/you/.local/lib/compote/compote",
      "debugAdapterArgs": ["debug", "--dap"],
      "attachCommands": ["compote-attach"],
      "timeout": 120
    }
  ]
}
```

- `debugAdapterExecutable` is the absolute path of compote: `where compote` gives it on Windows, `which compote` elsewhere.
- Add the options of `compote debug` to `debugAdapterArgs`: `--udid` with several devices, `--attach`, or an app.
- `compote-attach` is a command compote gives lldb-dap. It opens the build and connects to the app.
- VS Code shows nothing while the app builds. If something fails, it says why.
- Any editor that speaks the Debug Adapter Protocol can do the same: its adapter is `compote debug --dap`, with an `attach` request whose `attachCommands` is `["compote-attach"]`.

### Creating a project

```bash
compote new Hello                       # SwiftUI app
compote new Notes -t tabs               # tab bar, list with navigation, settings
compote new Weather -t widget           # app + home screen widget extension
```

| Option | Description |
|---|---|
| `-t, --template app\|tabs\|widget` | Project template (default: `app`). |
| `--org-id <id>` | Your reverse-DNS prefix, such as `com.yourname`. The bundle ID becomes `<org-id>.<name>`. Remembered for later projects. |
| `--bundle-id <id>` | Full bundle ID, instead of deriving it from the org ID. |
| `--no-git` | Don't create a git repository. |
| `--skip-setup` | Don't run `compote setup` first. |

The first time, compote asks for your org ID if you don't pass one. Every project gets
`compote.yml`, `.gitignore`, `.editorconfig`, VS Code recommendations, a README, an
`AppEnvironment` helper for [environments](configuration.md#environments), and a git repository with no commit.

### Logs

```bash
compote logs                 # in a project folder: the project's app
compote logs Hello           # by executable name or bundle ID
compote logs --match error   # only lines containing "error"
```

`compote logs` streams what the app logs with `Logger`, `os_log` or `NSLog`. Swift's
`print()` writes to standard output, which iOS doesn't record. Make values visible with
`privacy: .public`, otherwise iOS shows `<private>`:

```swift
logger.info("Loaded \(items.count, privacy: .public) items")
```

| Option | Description |
|---|---|
| `--env <name>` | Follow the app of an environment, when it has its own bundle ID. |
| `--frameworks` | Also show what system frameworks (UIKit, …) log inside the app. |
| `--all-processes` | Show the whole device log. |
| `--match <text>` | Only show lines containing the text (case-insensitive). |

It also accepts `--udid`, `--usb`, `--network`, `--all` and `--host`.

## Devices

| Command | Description |
|---|---|
| `compote devices` | List the devices plugged in, and those paired for Wi-Fi that answer on the network. Waits for one unless `--no-wait`. |
| `compote install <path>` | Install an `.app` or `.ipa`. `--keep-ipa` also leaves the `.ipa` on the device. See [Getting an app back](#getting-an-app-back). |
| `compote fetch <app> [directory]` | Copy an installed app back from the device. See [Getting an app back](#getting-an-app-back). |
| `compote launch <app> [-- args…]` | Launch an installed app. `--console` follows it like `compote dev`. |
| `compote debug [app]` | Debug an app with lldb, the project's by default. See [Debugging](#debugging). |
| `compote crashes [app]` | List the app's crash reports and show the latest one. |
| `compote refresh [app…]` | Sign again and reinstall the apps whose signature is about to end. See [Refreshing apps](#refreshing-apps). |
| `compote uninstall <bundle-id>` | Uninstall an app. `--watch` also removes its [watch app](#a-watch-app-with-a-free-account), when compote put it on the watch. |
| `compote watch forget` | Make the paired Apple Watch forget compote. |
| `compote info` | Show the device's name, model, iOS version, battery and storage. See [Device information](#device-information). |
| `compote photos list` | List the photos and videos on the device. See [Photos and videos](#photos-and-videos). |
| `compote photos pull <directory>` | Copy the photos and videos to a directory. |
| `compote capture network <file>` | Record the device's network packets for Wireshark. See [Network captures](#network-captures). |
| `compote capture bluetooth <file>` | Record the device's Bluetooth packets for Wireshark. See [Bluetooth captures](#bluetooth-captures). |
| `compote reboot` | Restart the device. See [Restarting and switching off](#restarting-and-switching-off). |
| `compote shutdown` | Switch off the device, after asking for confirmation. |
| `compote wifi enable` | Pair the device on USB for Wi-Fi. See [Wi-Fi](#wi-fi). |
| `compote wifi status` | Show which devices are paired for Wi-Fi. |

`compote install`, `uninstall`, `fetch`, `launch`, `debug`, `crashes`, `info`, `photos`, `capture`, `reboot` and `shutdown` accept `--udid`, `--usb`, `--network`, `--all` and `--host`; `compote devices` accepts `--usb`, `--network` and `--all`. `compote wifi enable` accepts `--udid`.

### Device information

`compote info` shows what the device says about itself, over USB or [Wi-Fi](#wi-fi):

```console
$ compote info
Name:          iPhone
Model:         iPhone16,1
iOS:           27.3
Battery:       82%, charging
Storage:       101.3 GB used, 26.7 GB free, 128.0 GB in total
Wi-Fi address: 02:00:00:00:00:01
UDID:          00008030-001A2B3C4D5E802E
```

`--json` prints the same for scripts, with sizes in bytes:

```console
$ compote info --json
{
  "udid": "00008030-001A2B3C4D5E802E",
  "connection": "usb",
  "name": "iPhone",
  "model": "iPhone16,1",
  "iosVersion": "27.3",
  "batteryLevel": 82,
  "batteryState": "charging",
  "storageUsedBytes": 101300000000,
  "storageFreeBytes": 26700000000,
  "storageTotalBytes": 128000000000,
  "wifiAddress": "02:00:00:00:00:01"
}
```

- A value the device doesn't give is left out of both outputs. `udid` and `connection` (`usb` or `wifi`) are always in the JSON.
- `batteryState` is `charging`, `full`, `not-charging` or `unplugged`.
- The model is Apple's identifier, not the name the device is sold under.
- Used storage is everything that isn't free, the system included.
- The Wi-Fi address is the MAC address of the device itself. A network sees another one when Private Wi-Fi Address is on for it.
- compote doesn't ask the device for its serial number, IMEI or phone number.
- Like `reboot`, it doesn't wait for a device: if none is reachable it fails and says where it looked. With several devices, `--json` needs `--udid`.
- The developer disk image isn't needed.

### Getting an app back

`compote fetch` copies an installed app from the device to a directory, to analyse it on another computer than the one that built it. Nothing has to be prepared at install, and it works over USB or [Wi-Fi](#wi-fi), from any computer the device trusts:

```console
$ compote fetch com.you.Hello hello
Restarted Hello.app, to have it copy itself. It will be closed.
The app copied its bundle. Fetching it...
Copied 5 files (573 KB) to /home/you/hello/Hello.app
```

- **The app is restarted, then closed**: what it hadn't saved is lost. iOS lets only the app itself read its files, so compote attaches to it as a debugger does and has it copy them to its temporary directory. compote removes that copy at the end; meanwhile it takes the size of the app on the device.
- The device must be unlocked, with Developer Mode on.
- It works for apps signed for development, as compote signs them. **Apps from the App Store can't be fetched**: iOS doesn't let a debugger attach to them, and Apple encrypts them.
- The files are those installed, frameworks, extensions and code signature included. On Linux and macOS, the executables and libraries are made executable.
- A file is never replaced: if `Hello.app` is already in the directory, `fetch` stops before it restarts the app.
- An app that is slow to start gets 30 seconds before it is made to copy. If it crashes, `fetch` fails; `compote crashes` shows why it crashed.
- The debug symbols of a `.dSYM` are never installed. Without them, the executable still has the names in its own symbol table, if it wasn't stripped.

To have the `.ipa` and the debug symbols too, leave them on the device when you install:

```console
$ compote install --keep-ipa --symbols Hello.app.dSYM compote/Hello.app
```

`compote fetch --kept` copies them, without restarting the app, and `--remove-kept` removes them from the device:

```console
$ compote fetch --kept com.you.Hello hello
Copied to /home/you/hello:
  Hello.ipa (4.1 MB), SHA-256 ...
  Hello.app.dSYM.zip (6.3 MB), SHA-256 ...
$ compote fetch --remove-kept com.you.Hello
Removed the files kept on the device.
```

- `fetch` without `--kept` says when such files are on the device.
- compote checks each file against the SHA-256 kept with it, and replaces no file.
- The files are in `Library/compote` in the app's data. They take that much more space on the device and in its backups, the app can read and delete them, and uninstalling the app removes them.
- If the app was installed again since, `fetch --kept` warns that the files may be those of an earlier build. `--keep-ipa` replaces the files kept before.
- `--symbols` takes a `.dSYM` or any file. compote doesn't make the `.dSYM`: run `dsymutil` on the built app's executable, on the computer that built it.

### Photos and videos

`compote photos list` shows what is in the device's photo library, newest first, and `compote photos pull` copies it:

```console
$ compote photos list --since 2026-12-01 --limit 3
2026-12-20 14:03    3.2 MB  101APPLE/IMG_1204.HEIC
2026-12-20 14:03    4.1 MB  101APPLE/IMG_1204.MOV
2026-12-18 09:41    2.7 MB  101APPLE/IMG_1203.HEIC
$ compote photos pull ~/Pictures/iPhone
...
Copied 118 files (1.2 GB) to /home/you/Pictures/iPhone. Already there: 2040 files.
```

- `--since YYYY-MM-DD` keeps the files modified on or after that day, in your time zone, and `--limit N` the N most recent files. Both commands take them. The date is the file's modification date, which for an edited photo is the date of the edit.
- **Photos kept only in iCloud are not on the device, so compote can neither list nor copy them.** With "Optimize iPhone Storage" on, that can be most of the library. To have the originals on the device, choose "Download and Keep Originals" in Settings > your name > iCloud > Photos.
- compote only reads: it never writes to the device or deletes from it.
- Files are copied as they are, with their modification date, into one folder per folder of the device (`100APPLE`, `101APPLE`...), since two of them can hold the same file name. A Live Photo is two files, a HEIC and a MOV, and `--limit` counts both. An edited photo is the original (`IMG_0002.HEIC`), the result (`IMG_E0002.HEIC`) and the edits (`IMG_0002.AAE`); `pull` copies the `.AAE` files of the photos it copies, `list` doesn't show them.
- A file already in the directory with the same size is skipped, so running the same command again copies only what is new, or the rest of an interrupted copy. An existing file with another size is never replaced: the copy is named `IMG_0002 (2).HEIC`. Use one directory per device.
- A file gets its name only once it is complete. If compote is killed during a copy, a `.compote-<number>.part` file can stay behind; a later pull into that folder removes it once it is an hour old.
- Characters Windows doesn't accept in file names are replaced with `_`, on every system.
- A file the device refuses to give doesn't stop the others; they are listed at the end, and the command fails.
- Both work over USB and [Wi-Fi](#wi-fi). Prefer the cable for a whole library: listing asks the device about each file, and videos are large.

### Network captures

`compote capture network` records the packets the device sends and receives, on Wi-Fi, cellular and VPNs, until you press Ctrl-C:

```console
$ compote capture network hello.pcapng --app com.example.Hello
Capturing the packets of Hello of iPhone to hello.pcapng. Press Ctrl-C to stop.
Captured 214 packets (163.0 kB) to hello.pcapng. Left out, from other processes: 1872.
```

Open the file with [Wireshark](https://www.wireshark.org) or `tshark -r hello.pcapng`; compote itself doesn't need them. To watch the packets as they come, write to the standard output with `-`:

```console
$ compote capture network - | wireshark -k -i -
```

- **A capture holds private data of the device's owner**: the servers and sites every app talks to, addresses, and the content of what isn't encrypted. Look at what is in it before you share it or attach it to a bug report. On Linux and macOS the file is readable by you only; on Windows it has the permissions of its folder. compote itself prints only counts.
- **HTTPS stays encrypted.** You see which servers an app talks to, when and how much, not the requests or the answers. compote doesn't decrypt anything.
- `--duration 30s` (or `5m`, `1h`) and `--count N` stop the capture by themselves, at the first one reached. `--count` counts the packets written, after `--app`.
- `--app` takes the bundle ID or the executable name of an installed app, or else the name of a process, such as `MobileSafari`: Apple's apps are not in the list of installed apps. It also keeps what a system process does for the app, such as a background download, when iOS says for whom it is. An app extension is a process of its own, with its own name. iOS gives the first 16 bytes of a name, so two processes whose names start with the same 16 are not told apart.
- Each packet's comment names its process, such as `Hello[512]`, or `nsurlsessiond[98] for Hello[512]`. In Wireshark, filter on it with `frame.comment contains "Hello"`. A packet iOS gives no process for has no comment.
- The format is pcapng, whatever the file's extension. Wi-Fi packets have their Ethernet header; those of cellular and VPN interfaces start at the IP header. With a VPN on, the same data can appear twice: in clear on `utun`, encrypted on the interface below.
- Packets are written as they come: if compote is interrupted or the device unplugged, the file is valid and holds everything received until then. When the device goes away, the command fails and says so.
- An existing file is never replaced.
- Use the cable: iOS 27 refuses a capture over [Wi-Fi](#wi-fi), and compote says so. Where iOS allows it, the capture includes compote's own connection to the device.
- In PowerShell, `|` changes binary data before version 7.4: use a newer one, or `cmd`.
- Like `compote info`, it doesn't wait for a device: if none is reachable it fails and says where it looked. With several devices, `-` needs `--udid`.
- The developer disk image isn't needed.

### Bluetooth captures

`compote capture bluetooth` records the packets between iOS and the device's Bluetooth controller (HCI), until you press Ctrl-C:

```console
$ compote capture bluetooth bluetooth.pcapng
Capturing the Bluetooth packets of iPhone to bluetooth.pcapng. Press Ctrl-C to stop.
Captured 342 packets (18.4 kB) to bluetooth.pcapng.
```

iOS gives these packets only while Apple's Bluetooth logging profile is installed on the device:

1. On the device, open [Apple's Profiles and Logs page](https://developer.apple.com/feedback-assistant/profiles-and-logs/?name=bluetooth) in Safari and download the profile "Bluetooth for iOS/iPadOS". Apple asks you to sign in.
2. Install it in Settings > General > VPN & Device Management. If no packet comes after that, restart the device.
3. When you are done, remove it from the same place. If captures come out empty later, check that it is still there.

After 5 seconds without a packet, compote says so on the error output, and goes on waiting: a device whose Bluetooth is quiet gives nothing either. Use Bluetooth on it, for example by connecting headphones.

- **A Bluetooth capture is more sensitive than a network one.** It can hold the keys of paired devices, with which their traffic can be decrypted, the names and addresses of the devices nearby, contacts sent to a car, and what is typed on a Bluetooth keyboard. Don't publish it or attach it to a public bug report. compote itself prints only counts.
- It shows what goes through this device's controller, before encryption on the air, and not what other devices say to each other.
- iOS may leave the sound of calls and music out.
- iOS also puts notes of its own among the packets. They are left out, and counted as not understood.
- `--duration`, `--count`, `-`, the file and an unplugged device work as for [network captures](#network-captures). There is no `--app`: iOS doesn't say for which app a packet is.
- It works over the cable and over [Wi-Fi](#wi-fi): unlike network captures, iOS 27.3 allows it there.
- iOS dates the packets in the device's local time. compote writes them in UTC, as Wireshark expects, from the time zone the device gives. A device whose time zone changes during a capture gives wrong times from there.
- The developer disk image isn't needed.

### Restarting and switching off

`compote reboot` restarts the device and `compote shutdown` switches it off, over USB or [Wi-Fi](#wi-fi):

```console
$ compote shutdown
Shut down iPhone (USB, udid: 00008030-001A2B3C4D5E802E)? compote can't switch it on again. [y/N] y
Shutting down iPhone (USB, udid: 00008030-001A2B3C4D5E802E).
```

- `compote shutdown` asks first. `-y, --yes` skips the question; without a terminal to ask on, such as in a script, `--yes` is required. `compote reboot` doesn't ask.
- Both return once the device has accepted, without waiting for it to go down or come back.
- Like `compote info` and unlike the other commands, they don't wait for a device: if none is reachable they fail and say where they looked.

### Wi-Fi

compote reaches an iPhone over Wi-Fi the way Xcode does, through Remote Pairing (iOS 17 or later). The device has to be paired once with its USB cable:

```console
$ compote wifi enable
00008030-001A2B3C4D5E802E is paired for Wi-Fi.
Record: /home/you/.config/compote/devices/00008030-001A2B3C4D5E802E/remote-pairing.plist
```

This allows network connections on the device and saves a Remote Pairing record that only you can read. Running it again is harmless: the saved record is checked again and kept.

```console
$ compote wifi status
00008030-001A2B3C4D5E802E: paired for Wi-Fi (on USB)
```

`(on USB)` means the device is plugged in right now. A device plugged in but not paired shows `not paired for Wi-Fi`.

From then on, unplug the cable: `compote dev`, `install`, `launch`, `logs` and `crashes` use the cable when the device is plugged in, and Wi-Fi otherwise. No flag is needed.

```console
$ compote devices
iPhone [Wi-Fi 192.168.1.18:49152]: 00008030-001A2B3C4D5E802E
$ compote dev
...
Installing to device: iPhone (Wi-Fi, udid: 00008030-001A2B3C4D5E802E)
```

- The computer and the iPhone must be on the same network, and the iPhone unlocked when compote first looks for it.
- compote finds the iPhone with mDNS (Bonjour), then remembers its address in `~/.config/compote/devices/<udid>/last-address`. An iPhone that sleeps stops answering mDNS but still answers at that address.
- `--usb` and `--network` force one transport.
- If the network blocks mDNS, give the address yourself once: `compote dev --host 192.168.1.18`. compote remembers it. The port defaults to 49152, the port iOS used in our tests; give another one as `192.168.1.18:PORT`.

## Refreshing apps

An app signed with a free Apple account stops opening after 7 days. `compote refresh` signs
again the apps that compote installed and whose signature ends within a day, and installs them
over themselves. It builds nothing, and the apps keep their data on the iPhone or iPad. An
app that is open is closed.

```console
$ compote refresh
com.yourname.Hello on iPhone: ends 2026-12-24 09:12
com.yourname.Notes on iPhone: ends 2026-12-28 18:40
com.yourname.Hello on iPhone: refreshed, ends 2026-12-30 21:05
```

| Option | Description |
|---|---|
| `[app…]` | Only these apps, by bundle ID or executable name. |
| `--within <days>` | Refresh the apps whose signature ends within this many days (1 by default). |
| `--dry-run` | Say what would be done. Reads the devices, changes nothing, doesn't call Apple. |

- What comes back is the app **as you last installed it from this computer**, with `compote
  dev`, `install` or `debug`. compote keeps a copy of it, so you can build again, clean or
  delete the project meanwhile. The copy takes the size of the app; it goes when you
  uninstall the app.
- Apps installed by a compote without this command, or from another computer, are not known:
  install them once more. An app installed since from another computer, under the same App ID
  and with the same executable name, can't be told from yours and would be replaced by your copy.
- An app you removed from the device is not put back: compote forgets it.
- It connects only to the devices it installed an app on, over USB or [Wi-Fi](#wi-fi), even if
  others are plugged in. A device that is absent or locked is left for next time, and the
  others go on.
- The apps keep their App IDs, and no new one is registered. If your account no longer has
  one of them, compote says so: install that app once more.
- With a free account, it also renews the [watch app](#a-watch-app-with-a-free-account) that
  compote put on the Apple Watch, after its iOS app. A watch that can't be reached, or no longer
  trusts compote, leaves the iOS app refreshed: the run ends with 1, and the next one tries the
  watch alone. A watch app you removed on the watch is not put back. The iPhone may erase the
  watch app's data on the way.
- It asks nothing and never logs in. When Apple no longer takes the saved login, it stops and
  says to run `compote auth login --force`.

| Exit code | Meaning |
|---|---|
| 0 | Every app that was due is refreshed, or none was. |
| 1 | An app that was due could not be refreshed: its device, or its Apple Watch, was away or locked, for example. |
| 3 | You must log in again. |

### Refreshing on a timer

`compote refresh` calls neither Apple nor a device while no app is due, so it can run every few
hours: the device only has to be reachable, and unlocked, at one of them during the last day.
Pair it [for Wi-Fi](#wi-fi) first. Try the command by hand before you put it on a timer.

**Linux**, with a systemd user timer. `~/.config/systemd/user/compote-refresh.service`:

```ini
[Unit]
Description=Refresh the apps compote installed

[Service]
Type=oneshot
ExecStart=%h/.local/bin/compote refresh
```

`~/.config/systemd/user/compote-refresh.timer`:

```ini
[Unit]
Description=Refresh the apps compote installed, every 4 hours

[Timer]
OnCalendar=00/4:00
RandomizedDelaySec=10min
Persistent=true

[Install]
WantedBy=timers.target
```

```bash
systemctl --user daemon-reload
systemctl --user enable --now compote-refresh.timer
journalctl --user -u compote-refresh    # what the last runs said
```

Correct `ExecStart` if `command -v compote` gives another path. User timers run while you are
logged in; `loginctl enable-linger` keeps them running after that.

**macOS**, with launchd. `~/Library/LaunchAgents/compote.refresh.plist`, with your own paths:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>compote.refresh</string>
  <key>ProgramArguments</key>
  <array>
    <string>/Users/you/.local/bin/compote</string>
    <string>refresh</string>
  </array>
  <key>StartInterval</key><integer>14400</integer>
  <key>StandardOutPath</key><string>/Users/you/Library/Logs/compote-refresh.log</string>
  <key>StandardErrorPath</key><string>/Users/you/Library/Logs/compote-refresh.log</string>
</dict>
</plist>
```

```bash
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/compote.refresh.plist
launchctl bootout gui/$(id -u)/compote.refresh    # to remove it
```

**Windows**, with the Task Scheduler, in PowerShell:

```powershell
$compote = (Get-Command compote).Source
$log = "$env:LOCALAPPDATA\compote-refresh.log"
$action = New-ScheduledTaskAction -Execute cmd.exe -Argument "/c `"`"$compote`" refresh >> `"$log`" 2>&1`""
$trigger = New-ScheduledTaskTrigger -Once -At (Get-Date) -RepetitionInterval (New-TimeSpan -Hours 4)
$settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Hours 1)
Register-ScheduledTask -TaskName 'compote refresh' -Action $action -Trigger $trigger -Settings $settings

Get-ScheduledTaskInfo 'compote refresh'      # LastTaskResult is the exit code
Unregister-ScheduledTask 'compote refresh'   # to remove it
```

The task runs while you are logged in, and a console window shows for as long as it runs.

## Apple Watch apps

`compote dev`, `compote install`, `dev sign` and `dev build --sign` also sign the watch app
that an app carries. With the iPhone, compote finds the Apple Watches paired with it. Before
it registers anything, it lists what your Apple account needs and doesn't have yet:

- the iPhone and each paired watch, registered as devices;
- an App ID for the watch app, beside the app's own.

How the watch app then gets on the watch depends on the account:

- **Paid account**: the iPhone sends it by itself, once it trusts the developer
  (Settings > General > VPN & Device Management).
- **Free account**: watchOS refuses it from the iPhone (`MIInstallerErrorDomain 111`), so
  compote puts it on the watch itself, through the iPhone. See
  [below](#a-watch-app-with-a-free-account).

compote takes an account that may have 10 App IDs or fewer for a free one.

- `compote app-id plan <app>` says the same and changes nothing.
- `compote dev sign` reaches no iPhone: give the watch with `--watch-udid <UDID>`.
- `compote dev build --sign` registers no device: only the watches that are registered
  already can open the watch app.
- An app that is for the watch alone is installed on the iPhone but not launched: open it on
  the watch. `compote debug` doesn't debug it.

### A watch app with a free account

`compote dev` and `compote install` install the iOS app first, then the watch app. Keep the
watch unlocked and near the iPhone.

1. The first time, compote asks before it writes a trust record on the watch, then the watch
   asks too: accept there. Without a terminal, pass `--trust-watch`.
2. Developer Mode must be on. Only you can turn it on, on the watch: Settings > Privacy &
   Security > Developer Mode. The watch restarts and asks to confirm. If the setting isn't
   there, compote offers to make it appear.
3. Open the app on the watch: compote can't open it from the computer.

If the watch app can't be installed, the iOS app stays, compote says why and exits with 1.
`compote dev` launches the iOS app all the same, and says the watch's error again when it
ends. `compote dev --watch` tries the watch again at each save. When nobody can be asked about
the trust record, or you answer no, both stop at once.

> [!WARNING]
> An update normally keeps the watch app's data, but it can erase them. When its own copy of
> the app is updated, the iPhone sometimes removes the watch app from the watch, with its data,
> before compote puts the new version there: seen once in the updates tried. compote can't
> prevent it. Keep nothing on the watch that you can't lose while you develop.

An update takes longer than a first install. The iPhone also sends its own copy of the new
version, which the watch refuses with a free account, and compote waits for the end of that: a
few seconds most often, up to 6 minutes when the watch doesn't answer the iPhone. compote reads
the iPhone's log to know when it is over. If the iPhone removed the app, compote installs it.

With `compote dev --watch`, count about 20 seconds more for each save that changes the watch app,
and about 10 when it stays the same: compote then only checks that it is still there. These are
estimates from the logs of a few installs of a small app.

| Command | What it does |
| --- | --- |
| `compote uninstall <app> --watch` | Removes the watch app, then the iOS app. |
| `compote watch forget` | Makes the watch forget compote, and checks that it did. Installed apps stay. |

- The trust record is a private key, kept in the watch's folder of `devices/` in compote's
  config directory. The iPhone's own record isn't touched.
- With several watches paired with the iPhone, compote installs on none: it can't tell which
  one it would reach.
- `compote refresh` renews the watch app too, once this version of compote has installed it.
- `compote debug` leaves the watch app out. The iPhone may then remove it from the watch, as
  above; `compote refresh`, or a new install, puts it back.
- To reach the watch, the iPhone opens ports for compote, which closes them when it ends, on
  Ctrl-C too. If it was killed, the next command that reaches the iPhone closes them, and so
  does unplugging the iPhone.

> [!NOTE]
> Tried on one watch, with watchOS 10.6.2, from Windows with the iPhone on USB.

## App IDs of a free account

Each app, each of its extensions and its watch app is signed under an App ID of your Apple
account. A free account may make 10 in 7 days (see [what a free account
allows](troubleshooting.md#apple-account-limits)). compote works out what they all need
together, and when Apple's count says they don't all fit, registers none.

At the limit, compote lists the App IDs it made before that no app on the device uses, and
you pick one, once or each time you sign this app. The app is then signed, installed and
launched under it; your project keeps its own bundle ID.

| Command | Description |
|---|---|
| `compote app-id plan <app>` | Say which App IDs a built `.app` needs, which would be new, and which could be used instead. Registers, signs and installs nothing. `--no-device` doesn't look at a device. |
| `compote app-id list` | List the apps you chose another App ID for. |
| `compote app-id forget <bundle ID>` | Sign that app under its own App ID again. |

Options of `compote dev`, `dev build --sign`, `dev sign`, `install` and `debug`:

| Option | Description |
|---|---|
| `--app-id <App ID>` | Use this one, as `app-id plan` shows it, such as `com.yourname.Old`. `own` is the app's own. Without a terminal, compote stops at the limit and asks for this option: it never picks one itself. |
| `--remember-app-id` | With `--app-id`, use it each time this app is signed. |
| `--replace-app` | Replace the app that is on the device under this App ID, without asking. |

- compote takes an App ID for its own when it has both the identifier (`XTL-<team>.…`) and
  the name (`XTool …`) that compote gives. Any other is taken for yours and never offered.
- iOS wants an extension's identifier to start with its app's, so an app with a widget or a
  watch app can only take an App ID that has another one under it.
- iOS treats two apps with the same identifier as one: installing under an App ID whose app
  is on the device replaces that app **and destroys its data**. compote says so and asks. It
  only sees the device it installs on: your other devices may still have the old app.
- Of the capabilities of a reused App ID (app groups, HealthKit…), the app gets those it asks
  for. compote names the ones that it asks for and the App ID lacks.
- Choices are kept in `app-ids.json` in compote's config directory (`~/.config/compote`, or
  `%APPDATA%\compote` on Windows), not in the project: they mean nothing for another account.

## Apple Developer Services

`compote ds` talks to Apple's developer services directly, with your saved login. Each
command only reads:

| Command | Description |
|---|---|
| `compote ds teams [list]` | Your development teams, their status and memberships. |
| `compote ds certificates [list]` | Certificates: type, serial number, expiry, and the name and team in their content. |
| `compote ds identifiers [list]` | Bundle identifiers (App IDs). |
| `compote ds devices [list]` | Registered devices: UDID, class, model, status. |
| `compote ds profiles [list]` | Provisioning profiles, with the teams, certificates, devices and entitlements they hold. |
| `compote ds anisette` | Freshly generated Anisette headers, a quick way to check that local Anisette works. |

Dates are printed in local time, as `12/22/2026, 3:04 PM`.
