"""Run hard.x and hard12.x of tests/guest/disk on XEiJ, from a SCSI disk of three parts.

    python tools/oracle/xeij_scsi.py SCSI.HDS --out DIR [--xnr DIR]

px68k has no SCSI, so this is the only comparison with the driver of a SCSI disk that
starts a real machine. SCSI.HDS is the user's disk: its start-up code, HUMAN.SYS and
COMMAND.X are taken from it, and nothing is written to it. The parts are those of
hard_disk.py. DIR gets the table and the disk afterwards. With --xnr, the tables and
parts that `XNR_DUMP_TVRAM=DIR cargo test -p xnr-kernel files_on_a_hard_disk` leaves
are compared with them; those are of a SASI disk, where _DRVCTRL has 42 for FF.
"""
import argparse
import concurrent.futures
import os
import shutil
import struct
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import hard_disk  # noqa: E402
from xeij import GUEST, Machine, privileged  # noqa: E402

FIRST, UNIT = 0x8000, 1024
# The key 1 cannot be pressed (see xeij.py), so hard12.x has another name there.
RUNS = {"hard": ("HARD", b"HARD", 1), "hard12": ("HARDN", b"HRDN", 2)}


def disk(boot, programs):
    hard_disk.FIRST = FIRST
    first, head, (human, command) = hard_disk.files_of(boot, ["HUMAN.SYS", "COMMAND.X"])
    files = [("HUMAN.SYS", 0x24, human), ("COMMAND.X", 0x20, command), ("CONFIG.SYS", 0x20, b"SHELL = \\COMMAND.X\r\n"), *programs]
    out = bytearray(first)
    start = FIRST // UNIT
    end = start + sum(hard_disk.PARTS)
    out[10:14] = struct.pack(">I", end * 2)
    out[0x804:0x810] = struct.pack(">III", end, end - 1, end - 1)
    out[0x810:0x900] = bytes(0xF0)
    for number, sectors in enumerate(hard_disk.PARTS):
        out[0x810 + number * 16:0x820 + number * 16] = struct.pack(">8sII", b"Human68k", (2 << 24 if number else 0) | start, sectors)
        body = bytearray(hard_disk.part(sectors, start, head, files if number == 0 else []))
        # On SCSI the start of the part is a long behind an empty one.
        body[0x1E:0x26] = struct.pack(">II", 0, start)
        out += body
        start += sectors
    return bytes(out)


def run(image, name, marker):
    """The table of a guest, and the disk as it is afterwards."""
    work = tempfile.mkdtemp(prefix="xnrx_")
    try:
        path = os.path.join(work, "disk.hds")
        with open(path, "wb") as handle:
            handle.write(image)
        machine = Machine("xeij", work, None, ["-sc0=" + path, "-boot=sc0", "-fd0=none", "-iplrom16=off"])
        try:
            for _ in range(12):
                machine.run(100)
                if any(line.startswith("A>") for line in machine.screen()):
                    break
            else:
                raise SystemExit(f"{name}: no prompt: {machine.screen()}")
            for key in [*name.lower(), "return"]:
                for action in ("press", "release"):
                    machine.key(key, action)
                    machine.run(4)
            for _ in range(60):
                machine.run(200)
                if machine.read(0xFE0, 4) == marker:
                    break
            else:
                raise SystemExit(f"{name}: no end: {machine.screen()[-3:]}")
            table = machine.read(machine.long(0xFE4), machine.long(0xFE8))
        finally:
            machine.close()
        with open(path, "rb") as handle:
            return table, handle.read()
    finally:
        shutil.rmtree(work, ignore_errors=True)


def compare(name, number, found, folder):
    table, image = found
    known = [open(os.path.join(folder, name + end), "rb").read() for end in ("-m3.bin", "-m3.hdf")]
    places = [at // 4 for at in range(0, max(len(table), len(known[0])), 4) if table[at:at + 4] != known[0][at:at + 4]]
    print(f"{name}: {len(table)} and {len(known[0])} bytes, {len(places)} longs differ: "
          + ", ".join(f"{at}: {table[at * 4:][:4].hex()} {known[0][at * 4:][:4].hex()}" for at in places[:12]))
    before, size = sum(hard_disk.PARTS[:number]) * UNIT, hard_disk.PARTS[number] * UNIT
    parts = [data[len(data) - sum(hard_disk.PARTS) * UNIT + before:][:size] for data in (image, known[1])]
    # Behind the first sector, which FORMAT.X and the tests write otherwise.
    places = [at for at in range(UNIT, size) if parts[0][at] != parts[1][at]]
    print(f"    the part: {len(places)} bytes differ, at {sorted({at % 32 for at in places})} of an entry of 32")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("boot")
    parser.add_argument("--out", required=True)
    parser.add_argument("--xnr")
    args = parser.parse_args()
    os.makedirs(args.out, exist_ok=True)
    programs = []
    for name, (there, _, _) in RUNS.items():
        with open(os.path.join(GUEST, "disk", name + ".x"), "rb") as handle:
            programs.append((there + ".X", 0x20, privileged(handle.read())))
    image = disk(args.boot, programs)
    with concurrent.futures.ThreadPoolExecutor() as pool:
        jobs = {name: pool.submit(run, image, there, marker) for name, (there, marker, _) in RUNS.items()}
        for name, job in jobs.items():
            found = job.result()
            for end, data in zip((".bin", ".hds"), found):
                with open(os.path.join(args.out, name + end), "wb") as handle:
                    handle.write(data)
            if args.xnr:
                compare(name, RUNS[name][2], found, args.xnr)


if __name__ == "__main__":
    main()
