#!/usr/bin/env python3
"""Fails when a program loads a library that a bare system doesn't have, or needs a newer glibc.

    python3 -I scripts/check-libraries.py <program>...

ELF through readelf (binutils), Windows' PE read here: the runners that build have Visual C++'s
runtime, so running the program there wouldn't show that it is missing.
"""

import re
import struct
import subprocess
import sys

GLIBC = (2, 35)  # Ubuntu 22.04
LINUX = re.compile(r"^(libc|libm|libdl|librt|libpthread|libgcc_s|ld-linux-(x86-64|aarch64))\.so\.\d+$")
# DLLs of Windows itself, on every edition.
WINDOWS = {
    "advapi32.dll", "bcrypt.dll", "bcryptprimitives.dll", "cfgmgr32.dll", "combase.dll",
    "crypt32.dll", "cryptbase.dll", "dbghelp.dll", "gdi32.dll", "iphlpapi.dll", "kernel32.dll",
    "ncrypt.dll", "ntdll.dll", "ole32.dll", "oleaut32.dll", "powrprof.dll", "psapi.dll",
    "secur32.dll", "setupapi.dll", "shell32.dll", "shlwapi.dll", "user32.dll", "userenv.dll",
    "version.dll", "winmm.dll", "ws2_32.dll",
}


def pe_libraries(data):
    """The DLLs of the import table and of the delayed imports."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    assert data[pe:pe + 4] == b"PE\0\0", "not a PE file"
    sections, optional_size = struct.unpack_from("<H12xH", data, pe + 6)
    optional = pe + 24
    assert struct.unpack_from("<H", data, optional)[0] == 0x20B, "not a 64-bit program"
    table = [struct.unpack_from("<8xIIII", data, optional + optional_size + 40 * i) for i in range(sections)]

    def offset(rva):
        for size, start, raw_size, raw in table:
            if start <= rva < start + max(size, raw_size):
                return raw + rva - start
        raise ValueError(f"no section holds {rva:#x}")

    names = []
    # (directory, size of an entry, where its name is)
    for directory, size, name_at in ((1, 20, 12), (13, 32, 4)):
        rva = struct.unpack_from("<I", data, optional + 112 + 8 * directory)[0]
        entry = offset(rva) if rva else None
        while entry is not None:
            name = struct.unpack_from("<I", data, entry + name_at)[0]
            if not name:
                break
            start = offset(name)
            names.append(data[start:data.index(b"\0", start)].decode())
            entry += size
    return names


def problems(path):
    with open(path, "rb") as file:
        data = file.read()
    if data[:2] == b"MZ":
        names = pe_libraries(data)
        assert names, "no import found: is the reading right?"
        print(f"{path} loads {', '.join(sorted(names, key=str.lower))}")
        return [n for n in names if n.lower() not in WINDOWS and not n.lower().startswith("api-ms-win-core-")]
    output = subprocess.run(["readelf", "-dVW", path], check=True, stdout=subprocess.PIPE).stdout.decode()
    names = re.findall(r"\(NEEDED\).*\[(.+)\]", output)
    versions = {tuple(map(int, v.split("."))) for v in re.findall(r"GLIBC_(\d+(?:\.\d+)+)", output)}
    assert names and versions, "no library found: is the reading right?"
    newest = max(versions)
    print(f"{path} loads {', '.join(names)}; glibc {'.'.join(map(str, newest))}")
    found = [n for n in names if not LINUX.match(n)]
    if newest[:2] > GLIBC:
        found.append(f"glibc {'.'.join(map(str, newest))}, newer than {'.'.join(map(str, GLIBC))}")
    return found


def main():
    failed = False
    for path in sys.argv[1:]:
        for problem in problems(path):
            print(f"error: {path} needs {problem}, which a bare system doesn't have", file=sys.stderr)
            failed = True
    sys.exit(1 if failed or len(sys.argv) == 1 else 0)


main()
