"""Run tests/guest/disk/hard.x and hard12.x on the oracle, from a SASI disk of
three parts, and keep their tables and the disk as it is afterwards.

    python tools/oracle/hard_disk.py --boot SASI.HDF --sram SRAM.DAT --out DIR

--boot is a SASI image of the user that starts Human68k. Only its start-up code
and its HUMAN.SYS and COMMAND.X are read. The new disk has a part A with those
and the guests, a part B with a FAT of 16 bits, and a part C with one of 12.
OUT/start.hdf is that disk before the runs, to give to XNR as well.
"""
import argparse
import concurrent.futures
import os
import shutil
import struct
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Mcp  # noqa: E402
from regbase import DEFAULT_EXE, ROOT, RTC_EPOCH  # noqa: E402

SECTOR = 1024
FIRST = 0x2100
# Sectors. Human68k makes the rest up from this for a SASI disk, whatever the
# table in the first sector says, so that it has to be what FORMAT.X makes.
PARTS = [8000, 5000, 3000]
ENTRIES = 512


def shape(sectors):
    """The sectors of a FAT, the first of the data, and whether links have 16 bits."""
    wide = sectors > 4085
    fat = 1
    while True:
        data = 1 + 2 * fat + ENTRIES * 32 // SECTOR
        clusters = sectors - data
        need = -(-((clusters + 2) * (4 if wide else 3) // 2) // SECTOR)
        if need <= fat:
            return fat, data, wide
        fat = need


def part(sectors, start, boot, files):
    """A formatted part, as Human68k lays it out, with files in its root."""
    fat_size, data, wide = shape(sectors)
    out = bytearray(sectors * SECTOR)
    out[:len(boot)] = boot
    out[0x12:0x24] = struct.pack(">HBBHHHBBII", SECTOR, 1, 2, 1, ENTRIES, sectors, 0xF8, fat_size, start, 0)[:18]
    links = [0xF8FF if wide else 0xFF8, 0xFFFF if wide else 0xFFF]
    for number, (name, attributes, body) in enumerate(files):
        first = len(links)
        count = max(1, -(-len(body) // SECTOR))
        links += [first + at + 1 for at in range(count - 1)] + [0xFFFF if wide else 0xFFF]
        at = (data + first - 2) * SECTOR
        out[at:at + len(body)] = body
        stem, _, kind = name.partition(".")
        entry = stem.ljust(8).encode() + kind.ljust(3).encode() + bytes([attributes]) + bytes(10)
        entry += struct.pack("<HHHI", 0, 0x5C21, first, len(body))
        root = (1 + 2 * fat_size) * SECTOR + number * 32
        out[root:root + 32] = entry
    table = bytearray(fat_size * SECTOR)
    for at, link in enumerate(links):
        if wide:
            struct.pack_into(">H", table, at * 2, link)
        else:
            pair = struct.unpack_from("<H", table, at * 3 // 2)[0] | (link << 4 if at & 1 else link)
            struct.pack_into("<H", table, at * 3 // 2, pair)
    out[SECTOR:SECTOR + len(table)] = out[SECTOR + len(table):SECTOR + 2 * len(table)] = table
    return bytes(out)


def files_of(boot, names):
    """Files of the root of the first part of the user's disk."""
    with open(boot, "rb") as handle:
        def at(place, length):
            handle.seek(place)
            return handle.read(length)
        head = at(FIRST, SECTOR)
        sector, cluster, fats, reserved, entries = struct.unpack(">HBBHH", head[0x12:0x1A])
        fat_size = head[0x1D]
        links = at(FIRST + reserved * sector, fat_size * sector)
        root = at(FIRST + (reserved + fats * fat_size) * sector, entries * 32)
        data = FIRST + (reserved + fats * fat_size) * sector + entries * 32
        found = {}
        for place in range(0, len(root), 32):
            entry = root[place:place + 32]
            name = entry[:8].decode("cp932", "replace").strip() + "." + entry[8:11].decode("cp932", "replace").strip()
            if name.upper() in names:
                link, length = struct.unpack("<HI", entry[26:])
                body = b""
                while link < 0xFFF8:
                    body += at(data + (link - 2) * cluster * sector, cluster * sector)
                    link = struct.unpack_from(">H", links, link * 2)[0]
                found[name.upper()] = body[:length]
    return at_start(boot), head, [found[name] for name in names]


def at_start(boot):
    with open(boot, "rb") as handle:
        return handle.read(FIRST)


def disk(boot, programs):
    """The disk of three parts."""
    first, head, (human, command) = files_of(boot, ["HUMAN.SYS", "COMMAND.X"])
    files = [("HUMAN.SYS", 0x24, human), ("COMMAND.X", 0x20, command), ("CONFIG.SYS", 0x20, b"SHELL = \\COMMAND.X\r\n")]
    files += [(os.path.basename(path).upper(), 0x20, open(path, "rb").read()) for path in programs]
    out = bytearray(first)
    out[0x410:0x500] = bytes(0xF0)
    # The first part starts by itself; the others are only there.
    start = FIRST
    for number, sectors in enumerate(PARTS):
        out[0x410 + number * 16:0x420 + number * 16] = struct.pack(">8sII", b"Human68k", (2 << 24 if number else 0) | start // 256, sectors * SECTOR // 256)
        out += part(sectors, start // 256, head, files if number == 0 else [])
        start += sectors * SECTOR
    return bytes(out)


def start_from_disk(sram):
    """The SRAM that has one SASI disk and starts from it."""
    with open(sram, "rb") as handle:
        out = bytearray(handle.read())
    out[0x18:0x1A] = b"\x80\0"
    out[0x5A] = 1
    return bytes(out)


def run(image, sram, name, marker, out):
    """One guest on the oracle: its table goes to OUT/NAME.bin, the disk to OUT/NAME.hdf."""
    work = tempfile.mkdtemp(prefix="xnrhd_")
    try:
        keropi = os.path.join(work, "sys", "keropi")
        os.makedirs(keropi)
        shutil.copyfile(os.path.join(ROOT, "keropi", "IPLROMXV.DAT"), os.path.join(keropi, "iplrom.dat"))
        shutil.copyfile(os.path.join(ROOT, "keropi", "cgrom.dat"), os.path.join(keropi, "cgrom.dat"))
        with open(os.path.join(keropi, "sram.dat"), "wb") as handle:
            handle.write(sram)
        path = os.path.join(work, "disk.hdf")
        with open(path, "wb") as handle:
            handle.write(image)
        mcp = Mcp([DEFAULT_EXE, "--mcp", "--no-window", "--mcp-layers", "all", "--system-dir", os.path.join(work, "sys"),
                   path], cwd=work)
        try:
            mcp.initialize()

            def call(tool, arguments):
                result, failed = mcp.tool(tool, arguments)
                if failed:
                    raise SystemExit(f"{name}: {tool} {arguments}: {result}")
                return result

            def read(address, length):
                data = b""
                while len(data) < length:
                    data += bytes.fromhex(call("arcl_read_mem", {"address": address + len(data),
                                                                 "length": min(65536, length - len(data))})["data"])
                return data

            started = call("arcl_run", {"frames": 4000, "text_match": "A>"})
            if started.get("stop_reason") != "text_match" and "matched_line" not in started:
                call("arcl_screenshot", {"path": os.path.join(out, name + ".png"), "inline": False})
                raise SystemExit(f"{name}: no prompt: {started}")
            call("arcl_type", {"text": f"{name}\n"})
            for _ in range(40):
                call("arcl_run", {"frames": 1000})
                if read(0xFE0, 4) == marker:
                    break
            else:
                call("arcl_screenshot", {"path": os.path.join(out, name + ".png"), "inline": False})
                raise SystemExit(f"{name}: no end")
            table, length = struct.unpack(">II", read(0xFE4, 8))
            with open(os.path.join(out, name + ".bin"), "wb") as handle:
                handle.write(read(table, length))
        finally:
            mcp.close()
        shutil.copyfile(path, os.path.join(out, name + ".hdf"))
    finally:
        shutil.rmtree(work, ignore_errors=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--boot", required=True)
    parser.add_argument("--sram", required=True, help="an SRAM the oracle has written")
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    os.makedirs(args.out, exist_ok=True)
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    guests = os.path.join(ROOT, "tests", "guest", "disk")
    image = disk(args.boot, [os.path.join(guests, "hard.x"), os.path.join(guests, "hard12.x")])
    with open(os.path.join(args.out, "start.hdf"), "wb") as handle:
        handle.write(image)
    sram, out = start_from_disk(args.sram), os.path.abspath(args.out)
    with concurrent.futures.ThreadPoolExecutor() as pool:
        guests = [("hard", b"HARD"), ("hard12", b"HRDN")]
        jobs = [(name, pool.submit(run, image, sram, name, marker, out)) for name, marker in guests]
        for name, job in jobs:
            job.result()
            print(name, "is done")


if __name__ == "__main__":
    main()
