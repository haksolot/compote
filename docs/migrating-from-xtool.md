# Migrating from xtool

compote is a fork of [xtool](https://github.com/xtool-org/xtool). Your projects work
as they are; only names and paths change.

| | xtool | compote |
|---|---|---|
| Command | `xtool` | `compote` |
| Project config | `xtool.yml` | `compote.yml` (`xtool.yml` is still read if `compote.yml` is missing) |
| Build output | `<project>/xtool/` | `<project>/compote/` |
| Editor integration | `.bsp/xtool.json` | `.bsp/compote.json` |
| Config and SDK | `~/.config/xtool/` | `~/.config/compote/` |
| Cache | `~/.cache/xtool/` | `~/.cache/compote/` |
| Anisette | remote server by default | generated locally |
| Environment variables | `XTL_*` | `COMPOTE_*` (`XTL_*` is still read; `COMPOTE_*` wins if both are set) |

## Move your setup

To reuse your xtool login and SDK instead of setting them up again:

```bash
cp -a --reflink=auto ~/.config/xtool ~/.config/compote
compote auth status
compote sdk status
```

If `compote auth status` reports a different Anisette provider, run `compote auth`
again: compote generates Anisette locally, and logins made through a remote Anisette
server aren't reused.

## Move a project

```bash
mv xtool.yml compote.yml
rm -rf xtool .bsp/xtool.json
```

Then replace `/xtool` with `/compote` in your `.gitignore`.

Installed apps keep their identifier, so `compote dev` updates them in place.
