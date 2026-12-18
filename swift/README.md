# compote, Swift implementation

This folder is the current implementation of compote, forked from
[xtool](https://github.com/xtool-org/xtool) with its full git history.

For installation and usage, see the [main README](../README.md) and the
[documentation](../docs/README.md).

## Build

```bash
swift build --product compote -c release
```

Or build and install with [`../scripts/install.sh`](../scripts/install.sh). The binary
needs the `*.bundle` folders from the build output next to it.

## What differs from xtool

- Local Anisette generation (from xtool [#443](https://github.com/xtool-org/xtool/pull/443)),
  with [swift-anisette](https://github.com/KishanBagaria/swift-anisette) vendored in
  [`Vendor/`](Vendor/) and patched to build on Linux.
- Retries on transient 502/503/504 responses from Apple (from xtool
  [#526](https://github.com/xtool-org/xtool/pull/526)).
- Renamed to `compote`: `compote.yml` (`xtool.yml` is still read), `~/.config/compote`,
  `~/.cache/compote`, `<project>/compote/`.

Internal module names (`XKit`, `XToolSupport`, …) are unchanged to keep merging upstream
changes easy.

## Inherited files

Some files still describe xtool and are kept for reference while this implementation
exists: [`README.xtool.md`](README.xtool.md), [`Documentation/`](Documentation/),
[`CONTRIBUTING.md`](CONTRIBUTING.md), and the GitHub configuration in `.github/`, which
GitHub ignores outside the repository root.
