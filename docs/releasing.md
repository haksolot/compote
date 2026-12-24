# Releasing compote

For maintainers. Pushing a tag `v<version>` runs
[`release.yml`](../.github/workflows/release.yml): it builds the three archives, runs each on a
system that didn't build it, and publishes them with their `SHA256SUMS`. Before the tag, try the
archives on a real iPhone, as below.

## What is in an archive

| File | Why |
|---|---|
| `compote` | The program. liblzma and, on Windows, Microsoft's C runtime are inside. |
| `compote-device` | `compote doctor` runs it to look at the iPhone. |
| `compote-adi` | compote runs it to generate the login headers. Unicorn and, on Linux, libatomic are inside. |
| `LICENSE`, `THIRD-PARTY-LICENSES.txt` | compote's licence, and those of every library in the first two programs. |
| `COMPOTE-ADI-LICENSE.txt` | The licence of `compote-adi`, the GPL version 2, those of its libraries, and the address of its source. |

`scripts/licences.py` writes the last two, and stops at a library without a licence.

Left out: `compote-mirror`, which needs FFmpeg beside it, and `compote-awdl`, which no command needs
until AirDrop works. Swift, the linker, the macro server, Anisette's files and the developer disk
image are downloaded by compote, pinned and checked: see [How it works](how-it-works.md).

## The source of compote-adi

compote is under the MIT licence. `compote-adi` contains Unicorn, so it is under the GNU General
Public License, version 2, and nothing of it is linked in the other programs.
`scripts/licences.py check` verifies both sides, on CI and before each archive is built.

Section 3 of that licence says that whoever distributes a program must

> a) Accompany it with the complete corresponding machine-readable source code, which must be
> distributed under the terms of Sections 1 and 2 above on a medium customarily used for software
> interchange;

or make a written offer valid for three years. What complete means:

> For an executable work, complete source code means all the source code for all modules it contains,
> plus any associated interface definition files, plus the scripts used to control compilation and
> installation of the executable. However, as a special exception, the source code distributed need
> not include anything that is normally distributed (in either source or binary form) with the major
> components (compiler, kernel, and so on) of the operating system on which the executable runs,
> unless that component itself accompanies the executable.

And for a download:

> If distribution of executable or object code is made by offering access to copy from a designated
> place, then offering equivalent access to copy the source code from the same place counts as
> distribution of the source code, even though third parties are not compelled to copy the source
> along with the object code.

So each release has `compote-adi-<version>-source.tar.gz` beside the archives.
`scripts/adi-source.py` makes it: the program, the source of every library it is compiled from at
the versions of `rust/Cargo.lock`, Unicorn's C code included, and the build scripts. The released
program is built from that file, without the network, so that nothing can be missing from it. Never
publish an archive without it, nor delete it while the archives stay.

What the compilers add is not in it: Rust's standard library, GCC's libatomic on Linux and
Microsoft's C runtime on Windows, taken from the unmodified tools the README of the source names.

A macOS archive isn't built. It would have to be signed with a Developer ID certificate and notarised
by Apple, which takes a paid developer account, or macOS refuses to open it.

## Build the archives by hand

On Windows, in Git Bash, with `LIBCLANG_PATH` set. It took 16 minutes on a laptop, and 2 GB of disk. The
source of `compote-adi` is written to `dist` too:

```bash
./scripts/build-release.sh v0.2.0
```

An archive built on your computer holds paths with the name of your account, from the C libraries, and
the script says so: try it, don't publish it. Those of `release.yml` hold the runner's.

On Linux, in Docker:

```bash
docker build -t compote-release -f scripts/release.Dockerfile scripts
docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME=/tmp/cargo \
    -v "$PWD:/src" -w /src compote-release ./scripts/build-release.sh v0.2.0
docker run --rm -v "$PWD/dist:/dist:ro" ubuntu:22.04 bash -euc '
    tar -xzf /dist/compote-0.2.0-linux-*.tar.gz -C /opt --strip-components=1
    /opt/compote --version; /opt/compote-device --help >/dev/null
    /opt/compote doctor --no-devices || [ $? = 1 ]'
```

The last command prints the version, then what is missing on a bare system. `compote-adi` must be
found there.

## Try an archive on an iPhone

Install it from its folder. On Windows, in PowerShell:

```powershell
Expand-Archive dist\compote-0.2.0-windows-x86_64.zip $env:TEMP\compote-try
$env:COMPOTE_FROM = "$env:TEMP\compote-try\compote-0.2.0-windows-x86_64"
.\scripts\get.ps1
$env:COMPOTE_FROM = $null
```

On Linux:

```bash
mkdir -p /tmp/compote-try
tar -xzf dist/compote-0.2.0-linux-*.tar.gz -C /tmp/compote-try --strip-components=1
COMPOTE_FROM=/tmp/compote-try sh scripts/get.sh
```

Then, in a new terminal, with the iPhone plugged in and unlocked. Take its UDID from
`compote devices` and give it to each command: another iPhone may be plugged in. Count half an hour, with Swift and the SDK already there: the first
build takes about three minutes.

| Command | What it shows |
|---|---|
| `compote --version` | compote, and the tag |
| `compote setup` | Installs what is missing, or says that Swift, the login and the SDK are there |
| `compote doctor` | No `✗`; the iPhone with its iOS version |
| `compote new Hello --bundle-id com.example.Hello --skip-setup` | The files it creates, then the next steps |
| `cd Hello`, then `compote dev --udid <UDID>` | `Build complete!`, `Installed.`, `Launching Hello.`; the app opens and its messages follow. Ctrl-C leaves it running |
| `compote logs Hello --udid <UDID>` | The app's messages while you use it. Ctrl-C ends it |
| `compote crashes Hello --udid <UDID>` | After a crash: the reports, and the backtrace of the latest one |

For the crash, add this to the `VStack` of `Sources/Hello/ContentView.swift` before `compote dev`, and
tap it:

```swift
Button("Crash") { fatalError("on purpose") }
```

A free Apple ID may make 10 App IDs in 7 days: this takes one. `compote uninstall com.example.Hello`
removes the app, and the installer with `COMPOTE_UNINSTALL=1` removes compote.
