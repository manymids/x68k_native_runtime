"""Run a text guest on the oracle and save its text VRAM or its table.

The guest is started from AUTOEXEC.BAT, with IOCS.X commented out of CONFIG.SYS
unless --keep-iocs is given. It writes a four-byte marker at $FE0 when it is
ready and then loops. With --table, the address at $FE4 and the length at $FE8
name the bytes to save. With --events, each line of the file is done when the guest
writes its number, from 1, at $FEC. The disk image in the repository is not modified.
"""
import argparse
import os
import shutil
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from inject_x import DATA_SECTOR, ROOT_ENTRIES, ROOT_OFF, SECTOR, inject  # noqa: E402
from mcp_stdio import Mcp  # noqa: E402
from regbase import DEFAULT_EXE, ROOT, RTC_EPOCH  # noqa: E402

MARKER = 0xFE0
REQUEST = 0xFEC
TVRAM = 0xE00000
TVRAM_LEN = 0x80000


# Drivers of the reference set-up that M3 has no part of.
DRIVERS = [b"PRNDRV.SYS", b"RSDRV.SYS", b"OPMDRV3.X", b"FDDEVICE.X"]


def disk_image(program, name, keep_iocs, keep_ask=True, keep_history=True, keep_drivers=True):
    with open(os.path.join(ROOT, "HUMAN302.XDF"), "rb") as handle:
        image = bytearray(handle.read())
    if not keep_iocs:
        image[image.index(b"DEVICE    = \\SYS\\IOCS.X")] = ord("*")
    if not keep_ask:
        image[image.index(b"DEVICE    = \\SYS\\ASK68K.SYS")] = ord("*")
    if not keep_history:
        image[image.index(b"DEVICE    = \\SYS\\HISTORY.X")] = ord("*")
    if not keep_drivers:
        for driver in DRIVERS:
            image[image.index(b"DEVICE    = \\SYS\\" + driver)] = ord("*")
    for index in range(ROOT_ENTRIES):
        at = ROOT_OFF + index * 32
        if image[at:at + 8] == b"AUTOEXEC":
            break
    else:
        raise SystemExit("AUTOEXEC.BAT is not on the disk")
    body = b"ECHO OFF\r\n" + name.encode("ascii") + b"\r\n\x1a"
    sector = DATA_SECTOR + int.from_bytes(image[at + 26:at + 28], "little") - 2
    image[sector * SECTOR:(sector + 1) * SECTOR] = body.ljust(SECTOR, b"\x00")
    image[at + 28:at + 32] = len(body).to_bytes(4, "little")
    inject(image, program, f"{name:<8}X  ")
    return image


def add_drivers(image, lines):
    """Put drivers of the host on the disk, each with its line in CONFIG.SYS."""
    for index in range(ROOT_ENTRIES):
        at = ROOT_OFF + index * 32
        if image[at:at + 11] == b"CONFIG  SYS":
            break
    else:
        raise SystemExit("CONFIG.SYS is not on the disk")
    sector = (DATA_SECTOR + int.from_bytes(image[at + 26:at + 28], "little") - 2) * SECTOR
    body = bytes(image[sector:sector + int.from_bytes(image[at + 28:at + 32], "little")])
    added = b""
    for line in lines:
        path, _, arguments = line.partition(" ")
        stem, extension = os.path.splitext(os.path.basename(path).upper())
        with open(path, "rb") as handle:
            inject(image, handle.read(), f"{stem:<8}{extension[1:]:<3}")
        added += f"DEVICE    = \\{stem}{extension} {arguments}".rstrip().encode("cp932") + b"\r\n"
    body = body.replace(b"ENVSET", added + b"ENVSET", 1)
    if added not in body or len(body) > SECTOR:
        raise SystemExit("no room in CONFIG.SYS")
    image[sector:sector + SECTOR] = body.ljust(SECTOR, b"\x00")
    image[at + 28:at + 32] = len(body).to_bytes(4, "little")


def blank_disk(image):
    """A formatted disk with nothing on it, of the kind of `image`."""
    blank = bytearray(len(image))
    blank[:SECTOR] = image[:SECTOR]
    blank[:2] = b"\x60\xfe"  # what would boot from it stays where it is
    for fat in (1, 3):
        blank[fat * SECTOR:fat * SECTOR + 3] = image[SECTOR:SECTOR + 3]
    return blank


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--x", required=True)
    parser.add_argument("--marker", required=True, help="four ASCII characters")
    parser.add_argument("--out", required=True)
    parser.add_argument("--keep-iocs", action="store_true")
    parser.add_argument("--no-ask", action="store_true", help="without the Japanese input program")
    parser.add_argument("--no-history", action="store_true", help="without the line editor of COMMAND.X")
    parser.add_argument("--bare", action="store_true", help="without the drivers for AUX, PRN and FM sound")
    parser.add_argument("--table", action="store_true")
    parser.add_argument("--frames", type=int, default=4000)
    parser.add_argument("--events")
    parser.add_argument("--second", action="store_true", help="a blank disk in drive B")
    parser.add_argument("--driver", action="append", default=[], metavar="FILE [ARGUMENTS]",
                        help="a driver of the host for CONFIG.SYS")
    args = parser.parse_args()
    events = []
    if args.events:
        with open(args.events, encoding="ascii") as handle:
            events = [line.split() for line in handle if line.strip() and line[0] != "#"]
    work = tempfile.mkdtemp(prefix="xnrtv_")
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    try:
        keropi = os.path.join(work, "sys", "keropi")
        os.makedirs(keropi)
        shutil.copyfile(os.path.join(ROOT, "keropi", "IPLROMXV.DAT"), os.path.join(keropi, "iplrom.dat"))
        shutil.copyfile(os.path.join(ROOT, "keropi", "cgrom.dat"), os.path.join(keropi, "cgrom.dat"))
        disk = os.path.join(work, "guest.xdf")
        with open(args.x, "rb") as handle:
            image = disk_image(handle.read(), "GUEST", args.keep_iocs, not args.no_ask,
                               not args.no_history, not args.bare)
        add_drivers(image, args.driver)
        with open(disk, "wb") as handle:
            handle.write(image)
        mcp = Mcp([DEFAULT_EXE, "--mcp", "--no-window", "--mcp-layers", "all",
                   "--system-dir", os.path.join(work, "sys"), disk], cwd=work)
        try:
            mcp.initialize()

            def read(address, length):
                data = b""
                while len(data) < length:
                    part, failed = mcp.tool("arcl_read_mem", {"address": address + len(data),
                                                              "length": min(65536, length - len(data))})
                    if failed:
                        raise SystemExit(str(part))
                    data += bytes.fromhex(part["data"])
                return data

            def act(event):
                kind, what = event[0], event[1:]
                if kind in ("press", "release"):
                    _, failed = mcp.tool("arcl_key", {"key": what[0], "action": kind})
                elif kind == "move":
                    _, failed = mcp.tool("arcl_mouse", {"action": "move", "dx": int(what[0]), "dy": int(what[1])})
                else:
                    _, failed = mcp.tool("arcl_mouse", {"action": kind.split("-")[0], "button": what[0]})
                if failed:
                    raise SystemExit(f"the oracle refused {event}")

            if args.second:
                # What is put in before the machine has started is forgotten.
                mcp.tool("arcl_run", {"frames": 400})
                second = os.path.join(work, "second.xdf")
                with open(second, "wb") as handle:
                    handle.write(blank_disk(image))
                answer, failed = mcp.tool("arcl_mount", {"action": "insert", "path": second})
                if failed:
                    raise SystemExit(str(answer))
            done = 0
            stride = 2 if events else 100
            for frame in range(stride, args.frames + 1, stride):
                mcp.tool("arcl_run", {"frames": stride})
                if events:
                    asked = int.from_bytes(read(REQUEST, 4), "big")
                    if asked > 0xFFFF:  # nobody has written it yet
                        asked = 0
                    while done < min(asked, len(events)):
                        act(events[done])
                        mcp.tool("arcl_run", {"frames": stride})
                        done += 1
                if read(MARKER, 4) == args.marker.encode("ascii"):
                    break
            else:
                where = mcp.tool("arcl_registers")[0].get("pc")
                with open(args.out + ".stopped", "wb") as handle:  # the text screen, to see why
                    handle.write(read(TVRAM, TVRAM_LEN))
                at, length = (int.from_bytes(read(MARKER + offset, 4), "big") for offset in (4, 8))
                if args.table and at + length <= 0x200000:
                    with open(args.out + ".partial", "wb") as handle:  # what it has noted so far
                        handle.write(read(at, length))
                raise SystemExit(f"the guest did not reach its marker, pc {where}")
            with open(args.out, "wb") as handle:
                if args.table:
                    handle.write(read(int.from_bytes(read(MARKER + 4, 4), "big"),
                                      int.from_bytes(read(MARKER + 8, 4), "big")))
                else:
                    handle.write(read(TVRAM, TVRAM_LEN))
            print("ready by frame", frame)
        finally:
            mcp.close()
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
