"""Rebuild the extra FLOAT probe and record M0 into tests/fe2.

Generates cases.txt and the probe from gen_extra.py, builds the probe, runs it
on a copy of HUMAN302 in the oracle, and reads the result table from guest RAM.
m0.bin is written only when the inputs M0 was given match cases.txt. Every call
in the set preserves D2 and D3, so a stale probe shows up there.
"""
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.normpath(os.path.join(HERE, "..", ".."))
OUT = os.path.join(ROOT, "tests", "fe2")
sys.path.insert(0, os.path.join(ROOT, "tools", "oracle"))
from inject_x import inject  # noqa: E402
from mcp_stdio import Mcp  # noqa: E402
from regbase import DEFAULT_EXE, PROMPT, RTC_EPOCH  # noqa: E402

GCC_BIN = os.environ.get("M68K_XELF_BIN", r"E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin")
ROW = 20


def build(work):
    """The elf2x68k linker is a shell script that looks for `python3`."""
    subprocess.run([sys.executable, os.path.join(HERE, "gen_extra.py")], check=True)
    source = os.path.join(work, "fex.c")
    shutil.move(os.path.join(HERE, "fex_extra.c"), source)
    shim = os.path.join(work, "bin")
    os.makedirs(shim)
    with open(os.path.join(shim, "python3"), "w", encoding="ascii", newline="\n") as handle:
        handle.write('#!/bin/sh\nexec "%s" "$@"\n' % sys.executable.replace("\\", "/"))
    env = dict(os.environ, PATH=os.pathsep.join([shim, GCC_BIN, os.environ["PATH"]]))
    probe = os.path.join(work, "fex.x")
    gcc = os.path.join(GCC_BIN, "m68k-xelf-gcc.exe")
    subprocess.run([gcc, "-mcpu=68000", "-O0", "-o", probe, source], check=True, env=env)
    return probe


def measure(work, probe, size):
    keropi = os.path.join(work, "sys", "keropi")
    os.makedirs(keropi)
    shutil.copyfile(os.path.join(ROOT, "keropi", "IPLROMXV.DAT"), os.path.join(keropi, "iplrom.dat"))
    shutil.copyfile(os.path.join(ROOT, "keropi", "cgrom.dat"), os.path.join(keropi, "cgrom.dat"))
    with open(os.path.join(ROOT, "HUMAN302.XDF"), "rb") as handle:
        image = bytearray(handle.read())
    with open(probe, "rb") as handle:
        inject(image, handle.read(), "FEX     X  ")
    disk = os.path.join(work, "HUMAN302.XDF")
    with open(disk, "wb") as handle:
        handle.write(image)
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    mcp = Mcp([DEFAULT_EXE, "--mcp", "--no-window", "--mcp-layers", "all",
               "--system-dir", os.path.join(work, "sys"), disk], cwd=work)
    try:
        mcp.initialize()
        mcp.tool("arcl_run", {"frames": 3000, "text_match": PROMPT})
        # The probe waits for a key after printing the table address.
        mcp.tool("arcl_command", {"command": "fex"})
        for _ in range(20):
            seen, _ = mcp.tool("arcl_run", {"frames": 3000, "text_match": "ADDR "})
            found = re.search(r"ADDR ([0-9A-F]{8})", str(seen))
            if found:
                break
        else:
            raise SystemExit("the probe did not print its table address")
        base = int(found.group(1), 16)
        table = b""
        while len(table) < size:
            part, _ = mcp.tool("arcl_read_mem", {"address": base + len(table),
                                                 "length": min(65536, size - len(table))})
            table += bytes.fromhex(part["data"])
        return table
    finally:
        mcp.close()


def main():
    work = tempfile.mkdtemp(prefix="xnrfex_")
    try:
        probe = build(work)
        with open(os.path.join(OUT, "cases.txt"), encoding="ascii") as handle:
            cases = [tuple(int(word, 16) for word in line.split()) for line in handle]
        table = measure(work, probe, len(cases) * ROW)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    for index, case in enumerate(cases):
        row = struct.unpack_from(">5I", table, index * ROW)
        if row[2:4] != case[3:5]:
            raise SystemExit(f"line {index + 1}: M0 was given another input; m0.bin is unchanged")
    with open(os.path.join(OUT, "m0.bin"), "wb") as handle:
        handle.write(table)
    print(len(cases), "rows recorded")


if __name__ == "__main__":
    main()
