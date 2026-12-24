#!/usr/bin/env python3
"""Writes the licences of everything compiled into compote's programs.

    python3 -I scripts/licences.py <target triple> <tag or commit> <output file>

Reads Cargo.lock's crates through `cargo metadata`, and in the source of each the licence files
it comes with. Fails when a crate declares no licence, so that none goes in unseen.
"""

import collections
import json
import pathlib
import re
import subprocess
import sys

ROOTS = ("compote", "compote-device")
LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense|credits|authors)", re.I)
# Text files only: not licence.rs or a folder of tools.
NOT_TEXT = {".rs", ".py", ".sh", ".c", ".h", ".toml", ".html"}

HEADER = """\
Licences of compote's programs, {version}
{line}

compote's own code is under the MIT licence: see LICENSE.

compote contains Unicorn {unicorn}, which is under the GNU General Public License, version 2: the
`compote` program as a whole is distributed under the terms of that licence, whose text is below.
Its source code is public:

- compote, with the scripts that build this archive: https://github.com/haksolot/compote, {version}
- Unicorn: https://crates.io/crates/unicorn-engine-sys/{unicorn}
- the other libraries: https://crates.io, at the versions listed here (rust/Cargo.lock)

Some libraries are under the Mozilla Public License 2.0 or the GNU Lesser General Public License
2.1; the same addresses have their source.
"""


def main():
    target, version, output = sys.argv[1:]
    root = pathlib.Path(__file__).resolve().parent.parent
    metadata = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target,
             "--manifest-path", str(root / "rust/Cargo.toml")],
            check=True, stdout=subprocess.PIPE,
        ).stdout
    )
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}

    # What is linked in: normal dependencies, not those of build scripts and tests.
    waiting = [id for id in metadata["workspace_members"] if packages[id]["name"] in ROOTS]
    linked = set()
    while waiting:
        id = waiting.pop()
        if id in linked:
            continue
        linked.add(id)
        for dependency in nodes[id]["deps"]:
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                waiting.append(dependency["pkg"])

    crates = sorted((packages[id] for id in linked), key=lambda p: (p["name"], p["version"]))
    texts = collections.OrderedDict()
    rows, undeclared = [], []
    for crate in crates:
        name = f"{crate['name']} {crate['version']}"
        folder = pathlib.Path(crate["manifest_path"]).parent
        files = [
            file for file in sorted(folder.iterdir())
            if file.is_file() and LICENCE_FILE.match(file.name) and file.suffix.lower() not in NOT_TEXT
        ]
        if crate["license_file"]:
            files.append(folder / crate["license_file"])
        licence = crate["license"] or (crate["license_file"] and "see its text")
        if not licence:
            undeclared.append(name)
        rows.append(f"{name}: {licence}" + ("" if files else " (its source has no licence file)")
                    + (f", {crate['repository']}" if crate["repository"] else ""))
        for file in dict.fromkeys(files):
            text = file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            texts.setdefault(text, []).append(f"{name} ({file.name})")
    if undeclared:
        sys.exit("No licence declared by: " + ", ".join(undeclared))

    # The standard library, compiled in too. rustc comes with its notices.
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], check=True, stdout=subprocess.PIPE)
    share = pathlib.Path(sysroot.stdout.decode().strip()) / "share/doc/rust"
    for name in ("COPYRIGHT", "LICENSE-APACHE", "LICENSE-MIT"):
        if (share / name).is_file():
            text = (share / name).read_text(encoding="utf-8").replace("\r\n", "\n").strip()
            texts.setdefault(text, []).append(f"Rust's standard library ({name})")

    unicorn = next(p["version"] for p in crates if p["name"] == "unicorn-engine-sys")
    header = HEADER.format(version=version, unicorn=unicorn, line="=" * (34 + len(version)))
    line = "-" * 80
    with open(output, "w", encoding="utf-8", newline="\n") as out:
        out.write(header + "\n" + "\n".join(rows) + "\n")
        for text, users in texts.items():
            out.write(f"\n{line}\n{chr(10).join(users)}\n{line}\n\n{text}\n")
    print(f"{output}: {len(crates)} crates, {len(texts)} texts")


main()
