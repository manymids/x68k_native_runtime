"""Run the S2 programs on M3 with the scripts of tests/s2.

    python tools/s2/m3.py XNR.EXE OUT_DIR [--picture]

Each program has a folder of its own as drive A: a copy of the files of the
user's HUMAN302.XDF, and for S2-3 tests/s2/draw.bas. OUT_DIR gets a folder of
snapshots for each, as tools/oracle/scenario.py writes for M0. Compare them
with those of the disks of `make_disks.py --bare`:

    python tools/s2/compare.py M0_DIR/ed OUT_DIR/ed start typed edited --m3
"""
import concurrent.futures
import os
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from make_disks import COMMANDS, DATA_SECTOR, ROOT, ROOT_ENTRIES, ROOT_OFF, SECTOR  # noqa: E402

PATH = "A:\\;A:\\SYS;A:\\BIN;A:\\BASIC2;A:\\ETC;"


def unpack(image, out):
    """The files of a disk as host files."""
    fat = image[SECTOR:3 * SECTOR]

    def read(cluster):
        data = b""
        while 2 <= cluster < 0xFF0:
            data += image[(DATA_SECTOR + cluster - 2) * SECTOR:(DATA_SECTOR + cluster - 1) * SECTOR]
            pair = fat[cluster * 3 // 2] | fat[cluster * 3 // 2 + 1] << 8
            cluster = pair >> 4 if cluster & 1 else pair & 0xFFF
        return data

    def walk(table, folder):
        os.makedirs(folder, exist_ok=True)
        for at in range(0, len(table), 32):
            entry = table[at:at + 32]
            if entry[0] == 0:
                break
            if entry[0] in (0xE5, 0x2E) or entry[11] & 8:
                continue
            name = (entry[:8] + entry[12:22].rstrip(b"\0")).decode("cp932").strip()
            extension = entry[8:11].decode("cp932").strip()
            path = os.path.join(folder, name + ("." + extension if extension else ""))
            data = read(entry[26] | entry[27] << 8)
            if entry[11] & 16:
                walk(data, path)
                continue
            with open(path, "wb") as handle:
                handle.write(data[:int.from_bytes(entry[28:32], "little")])

    walk(image[ROOT_OFF:ROOT_OFF + ROOT_ENTRIES * 32], out)


def program(xnr):
    """How to start it: a script stands for an XNR on another machine."""
    return [sys.executable, xnr] if xnr.endswith(".py") else [xnr]


def run(xnr, image, out, name, more):
    folder = tempfile.mkdtemp(prefix="xnrs2_")
    try:
        unpack(image, folder)
        with open(os.path.join(ROOT, "tests", "s2", "draw.bas"), "rb") as handle:
            text = handle.read().replace(b"\r\n", b"\n").replace(b"\n", b"\r\n") + b"\x1a"
        with open(os.path.join(folder, "DRAW.BAS"), "wb") as handle:
            handle.write(text)
        os.makedirs(os.path.join(out, name), exist_ok=True)
        done = subprocess.run(
            [*program(xnr), "scenario", "--m3", "--script", os.path.join(ROOT, "tests", "s2", f"{name}.txt"),
             "--out", os.path.join(out, name), "--path", PATH, *more, "--drive", folder, "--writable",
             "--cgrom", os.path.join(ROOT, "keropi", "cgrom.dat"), *COMMANDS[name].split()],
            capture_output=True, text=True, encoding="utf-8", timeout=300 * int(os.environ.get("XNR_TEST_SLOWNESS", "1")))
        said = [line for line in done.stderr.splitlines() if line.startswith("xnr:")]
        return f"{name}: " + ("; ".join(said) if done.returncode else "ran to the end")
    finally:
        shutil.rmtree(folder)


def main():
    xnr, out = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    with open(os.path.join(ROOT, "HUMAN302.XDF"), "rb") as handle:
        image = handle.read()
    with concurrent.futures.ThreadPoolExecutor() as pool:
        for line in pool.map(lambda name: run(xnr, image, out, name, sys.argv[3:]), COMMANDS):
            print(line)


if __name__ == "__main__":
    main()
