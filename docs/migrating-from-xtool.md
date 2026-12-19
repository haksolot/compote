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

The first time you run compote, if `~/.config/compote` doesn't exist yet and
`~/.config/xtool` does, compote offers to reuse your xtool login and SDK:

```
Found an xtool configuration in /home/you/.config/xtool.
Reuse its login and SDK for compote? xtool's copy is kept. [Y/n]
```

Answering yes links `data/` (your login) and `darwin.xtoolsdk/` (the SDK) into a new
`~/.config/compote`. The files are hard links, so the SDK takes no extra disk space,
and nothing in `~/.config/xtool` is moved, changed or deleted: xtool keeps working.
When compote isn't run from a terminal (a script, CI), it does this without asking
and prints a line saying so. compote asks only once: answering no creates an empty
`~/.config/compote`, and the question doesn't come back. `$XDG_CONFIG_HOME` is
honoured in place of `~/.config`.

To do it by hand instead, before running compote for the first time:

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
