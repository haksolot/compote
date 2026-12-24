# compote, Swift implementation (deprecated)

> [!WARNING]
> compote is now the Rust program in [`../rust/`](../rust/). This one is no longer released or
> developed, and will be removed. The documentation in `../docs/` doesn't describe it.

This folder is the first implementation of compote, up to 0.1.0, forked from
[xtool](https://github.com/xtool-org/xtool) with its full git history.

## Build

```bash
swift build --product compote -c release
```

The binary needs the `*.bundle` folders from the build output next to it.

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
