#!/usr/bin/env python3
"""The licences of everything compiled into compote's programs.

    python3 -I scripts/licences.py check
    python3 -I scripts/licences.py write <target triple> <tag> <folder>

`check` fails when compote or compote-device links something under the GPL, or when compote-adi,
which is under the GPL version 2, links something that can't go with it (ADR-cbd0): the Apache
licence alone, OpenSSL's terms and whatever isn't listed below. It looks at the crates of every
system compote is released for, read from Cargo.lock through `cargo metadata`.

`write` puts THIRD-PARTY-LICENSES.txt and COMPOTE-ADI-LICENSE.txt in the folder, with the licence
files each crate comes with. Both fail on a crate that declares no licence.
"""

import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGETS = ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "x86_64-pc-windows-msvc",
           "aarch64-apple-darwin")
MIT_PROGRAMS = ("compote", "compote-device")
GPL_PROGRAMS = ("compote-adi",)

# https://www.gnu.org/licenses/license-list.html: compatible with the GPL version 2.
WITH_GPL_2 = {
    "0BSD", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0", "ISC", "MIT", "MIT-0", "Unlicense",
    "Zlib", "GPL-2.0", "GPL-2.0-only", "GPL-2.0-or-later", "LGPL-2.1", "LGPL-2.1-only",
    "LGPL-2.1-or-later",
}

LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense|credits|authors)", re.I)
# Text files only: not licence.rs or a folder of tools.
NOT_TEXT = {".rs", ".py", ".sh", ".c", ".h", ".toml", ".html"}

MIT_HEADER = """\
Licences of compote {version}
{line}

compote's own code is under the MIT licence: see LICENSE. The programs `compote` and
`compote-device` also contain the libraries below, under their own licences. The source of each is
at https://crates.io, at the version listed here.

`compote-adi` is a separate program, under the GNU General Public License, version 2: see
COMPOTE-ADI-LICENSE.txt.
"""

GPL_HEADER = """\
Licence of compote-adi {version}
{line}

compote-adi is free software: you can redistribute it and modify it under the terms of the GNU
General Public License, version 2, whose text is below. It comes WITHOUT ANY WARRANTY; see that
licence for the details. compote starts it as a separate program, and is not under this licence.

Its complete source, with that of Unicorn and of the other libraries it contains and the scripts
that build it, is at the same place as this program:

https://github.com/haksolot/compote/releases/download/{version}/compote-adi-{number}-source.tar.gz

It contains:
"""


def accepts(expression, allowed):
    """Whether the SPDX expression leaves a choice where `allowed(licence)` is always true."""
    tokens = re.findall(r"[()]|[^\s()/]+|/", expression)

    def alternatives():
        value = conjunction()
        while tokens and tokens[0] in ("OR", "/"):
            tokens.pop(0)
            value = conjunction() or value
        return value

    def conjunction():
        value = single()
        while tokens and tokens[0] == "AND":
            tokens.pop(0)
            value = single() and value
        return value

    def single():
        token = tokens.pop(0)
        if token == "(":
            value = alternatives()
            assert tokens.pop(0) == ")", expression
            return value
        if tokens and tokens[0] == "WITH":
            tokens.pop(0)
            token += " WITH " + tokens.pop(0)
        return allowed(token)

    value = alternatives()
    assert not tokens, f"can't read the licence `{expression}`"
    return value


def is_gpl(licence):
    return re.match(r"A?GPL-", licence) is not None


def cargo(*arguments):
    command = ["cargo", *arguments, "--locked", "--manifest-path", str(ROOT / "rust/Cargo.toml")]
    return subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout.decode()


def linked(target, programs):
    """The crates linked in the programs, for these programs' own features: neither what runs while
    they are compiled (build scripts, procedural macros) nor what only their tests use."""
    chosen = [word for program in programs for word in ("-p", program)]
    tree = cargo("tree", *chosen, "--target", target, "-e", "normal,no-proc-macro", "--prefix", "none",
                 "--format", "{p}")
    names = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    metadata = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", target))
    crates = sorted((p for p in metadata["packages"] if (p["name"], "v" + p["version"]) in names),
                    key=lambda p: (p["name"], p["version"]))
    assert len(crates) >= len(names) and set(programs) <= {c["name"] for c in crates}
    undeclared = [c["name"] for c in crates if not (c["license"] or c["license_file"])]
    if undeclared:
        sys.exit("error: no licence declared by: " + ", ".join(undeclared))
    return crates


def problems(crates, gpl):
    """The crates that can't be linked in a program under the GPL version 2, or in one that isn't."""
    for crate in crates:
        licence = crate["license"]
        name = f"{crate['name']} {crate['version']} ({licence or 'see its licence file'})"
        if gpl:
            if not licence or not accepts(licence, lambda one: one in WITH_GPL_2):
                yield f"{name} can't go with the GPL version 2"
        elif crate["name"].startswith("unicorn") or not accepts(licence or "", lambda one: not is_gpl(one)):
            yield f"{name} is under the GPL"


def check():
    # The reading of licences first: a mistake there would let anything through.
    for expression, mit, gpl in (
        ("MIT", True, True), ("MIT OR Apache-2.0", True, True), ("Apache-2.0/MIT", True, True),
        ("Apache-2.0", True, False), ("GPL-2.0", False, True), ("GPL-3.0-only", False, False),
        ("MIT AND GPL-2.0-only", False, True), ("(MIT OR Apache-2.0) AND OpenSSL", True, False),
        ("Apache-2.0 WITH LLVM-exception", True, False), ("MIT OR GPL-2.0-only", True, True),
        ("LGPL-2.1-or-later", True, True), ("MIT AND (AGPL-3.0-only OR Apache-2.0)", True, False),
    ):
        crate = [{"name": "a", "version": "1", "license": expression}]
        assert not list(problems(crate, gpl=False)) == mit, expression
        assert not list(problems(crate, gpl=True)) == gpl, expression

    failed = False
    for target in TARGETS:
        for programs, gpl in ((MIT_PROGRAMS, False), (GPL_PROGRAMS, True)):
            crates = linked(target, programs)
            print(f"{target}: {len(crates)} crates in {' and '.join(programs)}")
            for problem in problems(crates, gpl):
                print(f"error: in {' and '.join(programs)}: {problem}", file=sys.stderr)
                failed = True
    sys.exit(1 if failed else 0)


def write_licences(output, header, crates):
    texts, rows = {}, []
    for crate in crates:
        name = f"{crate['name']} {crate['version']}"
        folder = pathlib.Path(crate["manifest_path"]).parent
        files = [
            file for file in sorted(folder.iterdir())
            if file.is_file() and LICENCE_FILE.match(file.name) and file.suffix.lower() not in NOT_TEXT
        ]
        if crate["license_file"]:
            files.append(folder / crate["license_file"])
        # Its text must come with the program, even when the crate forgot it.
        if not files and "LGPL-2.1" in (crate["license"] or ""):
            files.append(ROOT / "scripts/licences/LGPL-2.1.txt")
        rows.append(f"{name}: {crate['license'] or 'see its text'}"
                    + ("" if files else " (its source has no licence file)")
                    + (f", {crate['repository']}" if crate["repository"] else ""))
        for file in dict.fromkeys(files):
            text = file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            texts.setdefault(text, []).append(f"{name} ({file.name})")

    # The standard library, compiled in too. rustc comes with its notices.
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], check=True, stdout=subprocess.PIPE)
    share = pathlib.Path(sysroot.stdout.decode().strip()) / "share/doc/rust"
    for name in ("COPYRIGHT", "LICENSE-APACHE", "LICENSE-MIT"):
        if (share / name).is_file():
            text = (share / name).read_text(encoding="utf-8").replace("\r\n", "\n").strip()
            texts.setdefault(text, []).append(f"Rust's standard library ({name})")

    line = "-" * 80
    with open(output, "w", encoding="utf-8", newline="\n") as out:
        out.write(header + "\n" + "\n".join(rows) + "\n")
        for text, users in texts.items():
            out.write(f"\n{line}\n{chr(10).join(users)}\n{line}\n\n{text}\n")
    print(f"{output}: {len(crates)} crates, {len(texts)} texts")


def write(target, version, folder):
    for name, header, programs in (
        ("THIRD-PARTY-LICENSES.txt", MIT_HEADER, MIT_PROGRAMS),
        ("COMPOTE-ADI-LICENSE.txt", GPL_HEADER, GPL_PROGRAMS),
    ):
        title = header.splitlines()[0].format(version=version)
        header = header.format(version=version, number=version.removeprefix("v"), line="=" * len(title))
        write_licences(pathlib.Path(folder) / name, header, linked(target, programs))


if sys.argv[1:] == ["check"]:
    check()
elif len(sys.argv) == 5 and sys.argv[1] == "write":
    write(*sys.argv[2:])
else:
    sys.exit(__doc__)
