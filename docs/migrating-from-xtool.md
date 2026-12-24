# Migrating from xtool

compote is a fork of [xtool](https://github.com/xtool-org/xtool). Your projects work
as they are; only names and paths change.

| | xtool | compote |
|---|---|---|
| Command | `xtool` | `compote` |
| Project config | `xtool.yml` | `compote.yml` (`xtool.yml` is still read if `compote.yml` is missing) |
| Build output | `<project>/xtool/` | `<project>/compote/` |
| Editor integration | `.bsp/xtool.json` | not there yet |
| Config and SDK | `~/.config/xtool/` | `~/.config/compote/` (`%APPDATA%\compote` on Windows) |
| Cache | `~/.cache/xtool/` | `~/.cache/compote/` (`%LOCALAPPDATA%\sh.compote` on Windows) |
| Anisette | remote server by default | generated locally |
| Environment variables | `XTL_*` | `COMPOTE_*`; see [the list](configuration.md#environment-variables) |

## Move your setup

compote can use the SDK that xtool installed. Before you run compote for the first time, link it
into compote's folder, which takes no more disk space:

```bash
mkdir -p ~/.config/compote
cp -al ~/.config/xtool/darwin.xtoolsdk ~/.config/compote/
compote sdk status
```

Nothing in `~/.config/xtool` is changed: xtool keeps working. Then log in with
`compote auth login`: a login made by xtool can't be reused, because compote presents a device of its
own to Apple.

## Move a project

```bash
mv xtool.yml compote.yml
rm -rf xtool .bsp/xtool.json
```

Then replace `/xtool` with `/compote` in your `.gitignore`.

Installed apps keep their identifier, so `compote dev` updates them in place.
