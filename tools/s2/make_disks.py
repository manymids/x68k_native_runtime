"""Make the disks of the S2 programs (reports/p3-s2.md) from the user's disks.

    python tools/s2/make_disks.py OUT_DIR [--bare]

HUMAN302.XDF gets one more line at the end of AUTOEXEC.BAT, and for S2-3 the
drawing program tests/s2/draw.bas. With --bare, CONFIG.SYS loads none of the programs that stay
in memory which M3 has no part of: the baseline for M3. The disks are for testing only and stay out of the repository.
"""
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "tools", "oracle"))
from inject_x import DATA_SECTOR, ROOT_ENTRIES, ROOT_OFF, SECTOR, inject  # noqa: E402

COMMANDS = {
    "ed": "ED MEMO.TXT",
    "switch": "SWITCH",
    "draw": "BASIC DRAW.BAS",
    "sprite": "BASIC \\ETC\\DEFSPTOOL.BAS",
}


def with_command(image, command):
    for index in range(ROOT_ENTRIES):
        at = ROOT_OFF + index * 32
        if image[at:at + 8] == b"AUTOEXEC":
            break
    else:
        raise SystemExit("AUTOEXEC.BAT is not on the disk")
    size = int.from_bytes(image[at + 28:at + 32], "little")
    sector = DATA_SECTOR + int.from_bytes(image[at + 26:at + 28], "little") - 2
    old = bytes(image[sector * SECTOR:sector * SECTOR + size]).rstrip(b"\x1a")
    body = old + command.encode("ascii") + b"\r\n\x1a"
    if len(body) > SECTOR:
        raise SystemExit("AUTOEXEC.BAT would need a second sector")
    image[sector * SECTOR:(sector + 1) * SECTOR] = body.ljust(SECTOR, b"\x00")
    image[at + 28:at + 32] = len(body).to_bytes(4, "little")


DRIVERS = ["ASK68K.SYS", "HISTORY.X", "IOCS.X", "PRNDRV.SYS", "RSDRV.SYS", "OPMDRV3.X", "FDDEVICE.X"]


def main():
    out, bare = sys.argv[1], "--bare" in sys.argv[2:]
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(ROOT, "HUMAN302.XDF"), "rb") as handle:
        human = handle.read()
    for name, command in COMMANDS.items():
        image = bytearray(human)
        for driver in DRIVERS if bare else []:
            image[image.index(b"DEVICE    = \\SYS\\" + driver.encode("ascii"))] = ord("*")
        with_command(image, command)
        if name == "draw":
            with open(os.path.join(ROOT, "tests", "s2", "draw.bas"), "rb") as handle:
                inject(image, handle.read().replace(b"\r\n", b"\n").replace(b"\n", b"\r\n") + b"\x1a",
                       "DRAW    BAS")
        with open(os.path.join(out, f"{name}.xdf"), "wb") as handle:
            handle.write(image)
    print("disks in", out)


if __name__ == "__main__":
    main()
