"""Start SX-WINDOW 3.10 on the oracle and in M3, give both the same mouse and
keys, and compare the picture dot by dot.

    python tools/s4/sxwindow.py XNR OUT --sram SRAM [GROUP]...

The disk is the user's SASI_HDD.HDF, which is only read. The oracle starts from
a copy; M3 gets its files in OUT/files. SRAM is one that starts from the hard
disk. M3 has one drive, so the icons of B and C are left out of the comparison.

The copy has other BUFFERS than the disk: the oracle takes a key interrupt for
a mistake when its routine is in $0B0000-$0BFFFF, where the disk's own setting
puts it.
"""
import argparse
import concurrent.futures
import os
import struct
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path[:0] = [os.path.join(ROOT, *part.split("/")) for part in ("tools/oracle", "tests/s2", "tools/s2", "tools/s4")]
from command import typed  # noqa: E402

# The partition of Human68k starts at this sector of 256 bytes.
PARTITION = 0x21 * 256
WIDTH, HEIGHT = 768, 512
DRIVES = (0, 130, 45, 231)


def to(x, y):
    """From the corner, in steps that the window system does not speed up."""
    steps = ["move -80 -80", "run 3"] * 12
    while x or y:
        dx, dy = min(x, 3), min(y, 3)
        steps += [f"move {dx} {dy}", "run 3"]
        x, y = x - dx, y - dy
    return steps + ["run 20"]


def by(dx, dy, times):
    return [f"move {dx} {dy}", "run 3"] * times + ["run 20"]


def click(*places):
    steps = []
    for place in places:
        steps += to(*place) + ["press-button left", "run 20", "release-button left", "run 60"]
    return steps


def menu(steps_down):
    """Hold the right button on the second icon and let go lower."""
    return ["move -80 -80", "run 3"] * 12 + by(7, 15, 3) + ["press-button right", "run 40"] + by(4, 7, steps_down) + [
        "release-button right", "run 400"]


ONE, TWO, THREE, FOUR = (150, 210), (117, 190), (138, 190), (117, 170)
PLUS, EQUALS = (200, 190), (200, 210)
GROUPS = {
    "menu": to(22, 45) + ["press-button right", "run 60", "snap menu", "release-button right", "run 60"],
    "calculator": menu(9) + ["snap open"] + click(TWO, PLUS) + ["snap plus"] + click(FOUR, THREE, EQUALS)
    + ["snap sum"],
    "clock": menu(11) + ["snap open", "run 1300", "snap later", "run 1300", "snap latest"],
    "characters": menu(7) + ["snap open"] + typed("abc 12") + ["run 60", "snap typed"],
    "editor": menu(3) + ["snap missing"] + typed("\n") + ["run 60", "snap closed"],
    "bin": to(22, 470) + ["press-button left", "run 10", "release-button left", "run 8"] * 2
    + ["run 400", "snap open"],
}


def unpack(disk, out):
    """The files of the partition, by its own block of parameters."""
    start = disk[PARTITION:]
    size, = struct.unpack(">H", start[0x12:0x14])
    cluster, fats = start[0x14], start[0x15]
    reserved, entries, small = struct.unpack(">HHH", start[0x16:0x1C])
    fat_size = start[0x1D]
    fats = fats if fats < 128 else 256 - fats
    root = reserved + fats * fat_size
    data = root + (entries * 32 + size - 1) // size
    wide = (small or struct.unpack(">I", start[0x1E:0x22])[0]) // cluster > 4085
    fat = start[reserved * size:(reserved + fat_size) * size]

    def after(at):
        if wide:
            return struct.unpack(">H", fat[at * 2:at * 2 + 2])[0]
        pair = fat[at * 3 // 2] | fat[at * 3 // 2 + 1] << 8
        return pair >> 4 if at & 1 else pair & 0xFFF

    def chain(at):
        parts = []
        while 2 <= at < (0xFFF8 if wide else 0xFF8) and len(parts) < 0x10000:
            first = (data + (at - 2) * cluster) * size
            parts.append(start[first:first + cluster * size])
            at = after(at)
        return b"".join(parts)

    def walk(table, folder):
        os.makedirs(folder, exist_ok=True)
        for at in range(0, len(table), 32):
            entry = table[at:at + 32]
            if entry[0] == 0:
                break
            if entry[0] == 0xE5 or entry[11] & 8:
                continue
            stem = entry[:8] + entry[12:22].rstrip(b"\0") if entry[12:22].strip(b"\0") else entry[:8]
            if stem[0] == 5:
                stem = b"\xe5" + stem[1:]
            kind = entry[8:11].rstrip(b" ")
            name = (stem.rstrip(b" ") + (b"." + kind if kind else b"")).decode("cp932", "replace")
            if not name.strip("."):
                continue
            for letter in '\\/:*?"<>|':
                name = name.replace(letter, "_")
            first, length = struct.unpack("<HI", entry[26:32])
            path = os.path.join(folder, name)
            if entry[11] & 16:
                walk(chain(first), path)
            else:
                with open(path, "wb") as handle:
                    handle.write(chain(first)[:length])

    walk(start[root * size:data * size], out)


def picture(folder, name):
    """The colour of each visible dot of the text screen."""
    with open(os.path.join(folder, name + "-text.bin"), "rb") as handle:
        text = handle.read()
    with open(os.path.join(folder, name + "-video.bin"), "rb") as handle:
        colours = struct.unpack(">16H", handle.read()[0x200:0x220])
    return [[colours[sum((text[plane * 0x20000 + y * 128 + x // 8] >> (7 - x % 8) & 1) << plane for plane in range(4))]
             for x in range(WIDTH)] for y in range(HEIGHT)]


def run(args, group):
    """The lines to print for one group."""
    names = [step.split()[1] for step in GROUPS[group] if step.startswith("snap ")]
    jobs = []
    for side in ("m0", "m3"):
        out = os.path.join(args.out, side, group)
        os.makedirs(out, exist_ok=True)
        start = ["run 2000"] + typed("sxwin\n") if side == "m0" else []
        script = out + ".txt"
        with open(script, "w", encoding="utf-8", newline="\n") as handle:
            handle.write("\n".join(start + ["run 1500"] + GROUPS[group]) + "\n")
        if side == "m0":
            command = [sys.executable, os.path.join(ROOT, "tools", "oracle", "scenario.py"), "--disk",
                       os.path.join(args.out, "start.hdf"), "--sram", args.sram, "--script", script, "--out", out]
        else:
            command = [args.xnr, "scenario", "--m3", "--script", script, "--out", out, "--cgrom",
                       os.path.join(ROOT, "keropi", "cgrom.dat"), "--device", r"\SYS\FLOAT2.X", "--device",
                       r"\SXWIN\SYS\FSX.X", "--drive", os.path.join(args.out, "files"), r"\sxwin\shell\sxwin.x"]
        jobs.append((side, out, subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)))
    lines = []
    for side, _, job in jobs:
        said = job.communicate()[0].decode("utf-8", "replace")
        if job.returncode:
            lines.append(f"{group}: {side} stopped: {said[-300:]}")
    for name in names if not lines else []:
        left, right = (picture(out, name) for _, out, _ in jobs)
        x0, y0, x1, y1 = DRIVES
        differ = [(x, y) for y in range(HEIGHT) for x in range(WIDTH)
                  if left[y][x] != right[y][x] and not (x0 <= x < x1 and y0 <= y < y1)]
        where = ""
        if differ:
            columns, rows = zip(*differ)
            where = f" in ({min(columns)}, {min(rows)})-({max(columns)}, {max(rows)})"
        lines.append(f"{group} {name}: {len(differ)} dots differ{where}")
    return lines


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("xnr", type=os.path.abspath)
    parser.add_argument("out", type=os.path.abspath)
    parser.add_argument("groups", nargs="*", metavar="GROUP")
    parser.add_argument("--sram", required=True, type=os.path.abspath)
    args = parser.parse_args()
    with open(os.path.join(ROOT, "SASI_HDD.HDF"), "rb") as handle:
        disk = handle.read()
    unpack(disk, os.path.join(args.out, "files"))
    with open(os.path.join(args.out, "start.hdf"), "wb") as handle:
        handle.write(disk.replace(b"BUFFERS   = 20 1024", b"BUFFERS   = 99 1024"))
    with concurrent.futures.ThreadPoolExecutor(6) as pool:
        for lines in pool.map(lambda group: run(args, group), args.groups or GROUPS):
            print(*lines, sep="\n")


if __name__ == "__main__":
    main()
