#!/usr/bin/env python3
"""Writes the complete source of compote-adi, which goes with every release (GPL version 2, section 3).

    python3 -I scripts/adi-source.py <tag, e.g. v0.2.0> <folder>

Makes <folder>/compote-adi-<version>-source.tar.gz: the program, the protocol crate, every library
they are compiled from (Unicorn's C code is one of them) and the scripts that build the release.
It builds with nothing else from the network; build-release.sh builds the program from it. The
same sources give the same archive.
"""

import gzip
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
CRATES = ("compote-adi", "compote-adi-protocol")
SCRIPTS = ("adi-source.py", "build-release.sh", "check-libraries.py", "licences.py", "release.Dockerfile")

README = """\
The complete source of compote-adi {version}, the program that runs Apple's ADI code in Unicorn for
compote. It is under the GNU General Public License, version 2: see crates/compote-adi/COPYING.

vendor/ has the source of every library it is compiled from, each under its own licence; Unicorn is
vendor/unicorn-engine-sys-*. To build it, with Rust {rust}, CMake, a C++ compiler and libclang:

    COMPOTE_BUILD_VERSION={version} cargo build --release --frozen

The program is then target/release/compote-adi. To use it, put it in the folder of `compote`, in
place of the one there, or set COMPOTE_ADI to its path.

scripts/ has what the release is built with, from the repository of compote,
https://github.com/haksolot/compote: build-release.sh gives the options of the compiler for each
system, and release.Dockerfile the system the Linux programs are built on. Left out here: the tests
of the program, which need the rest of compote.
"""


def text(path):
    """The file as the repository has it: Git may have given it Windows' line endings."""
    return path.read_bytes().replace(b"\r\n", b"\n")


def copy_crate(name, folder):
    source = ROOT / "rust/crates" / name
    for file in sorted(source.rglob("*")):
        inside = file.relative_to(source)
        if file.is_dir() or inside.parts[0] in ("tests", "target"):
            continue
        content = text(file)
        if inside.name == "Cargo.toml":
            # What only the tests use: the rest of compote.
            content = re.sub(rb"\n\[dev-dependencies\]\n(?:[^\[\n].*\n|\n)*", b"\n", content)
        target = folder / "crates" / name / inside
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(content)


def checksums(lock):
    # Read by hand: Python has a reader of TOML from 3.11 only, and Ubuntu 22.04 has 3.10.
    package = r'\[\[package\]\]\nname = "(.+)"\nversion = "(.+)"\nsource = .+\nchecksum = "(.+)"\n'
    return {(name, version): sum for name, version, sum in re.findall(package, text(lock).decode())}


def main():
    tag, output = sys.argv[1:]
    name = f"compote-adi-{tag.removeprefix('v')}-source"
    output = pathlib.Path(output).resolve() / f"{name}.tar.gz"
    rust = subprocess.run(["rustc", "--version"], check=True, stdout=subprocess.PIPE).stdout.decode().split()[1]
    with tempfile.TemporaryDirectory(prefix="compote-adi-") as work:
        folder = pathlib.Path(work) / name
        for crate in CRATES:
            copy_crate(crate, folder)
        manifest = text(ROOT / "rust/Cargo.toml").decode()
        parts = [re.search(pattern, manifest)[0] for pattern in
                 (r'\[workspace\]\nresolver = .+\nmembers = .+\n', r"\[workspace\.package\]\n(?:.+\n)+")]
        (folder / "Cargo.toml").write_bytes("\n".join(parts).encode())
        (folder / "README").write_bytes(README.format(version=tag, rust=rust).encode())
        (folder / "LICENSE").write_bytes(text(ROOT / "LICENSE"))
        (folder / "scripts").mkdir()
        for script in SCRIPTS:
            (folder / "scripts" / script).write_bytes(text(ROOT / "scripts" / script))

        # The versions of compote's Cargo.lock; cargo leaves out those not needed here.
        lock = folder / "Cargo.lock"
        lock.write_bytes(text(ROOT / "rust/Cargo.lock"))
        environment = {k: v for k, v in os.environ.items() if "RUSTFLAGS" not in k}
        config = subprocess.run(["cargo", "vendor", "--versioned-dirs", "vendor"], cwd=folder, check=True,
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=environment).stdout
        (folder / ".cargo").mkdir()
        (folder / ".cargo/config.toml").write_bytes(config.replace(b"\r\n", b"\n"))
        lock.write_bytes(text(lock))
        ours, repository = checksums(lock), checksums(ROOT / "rust/Cargo.lock")
        changed = [package for package in ours if repository.get(package) != ours[package]]
        assert ours and not changed, f"other versions than Cargo.lock's: {changed}"
        for package, version in ours:
            assert (folder / f"vendor/{package}-{version}/Cargo.toml").is_file(), f"no source of {package}"

        def plain(member):
            member.uid = member.gid = 0
            member.uname = member.gname = ""
            member.mtime = 1767225600  # 2026-01-01
            member.mode = 0o755 if member.isdir() or member.name.endswith(".sh") else 0o644
            return member

        output.parent.mkdir(parents=True, exist_ok=True)
        with open(output, "wb") as raw, gzip.GzipFile("", "wb", 9, raw, mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode="w", format=tarfile.PAX_FORMAT) as archive:
                for path in [folder, *sorted(folder.rglob("*"), key=lambda p: p.relative_to(folder).as_posix())]:
                    archive.add(path, path.relative_to(folder.parent).as_posix(), recursive=False, filter=plain)
        shutil.rmtree(folder, ignore_errors=True)
    print(f"{output}: compote-adi {tag} and {len(ours)} libraries, {output.stat().st_size / 1e6:.1f} MB")


main()
