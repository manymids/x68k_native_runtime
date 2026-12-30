"""Run guests of tests/guest on both oracles, px68k and XEiJ, and tell where their tables differ.

    python tools/oracle/xeij.py --out DIR [NAME...]

The guests, their disk and their markers are those of text_vram.py. XNR agrees with
px68k in what the tests of xnr-kernel compare, so a difference here may be a habit of
px68k that XNR has taken over. OUT/NAME.px68k and OUT/NAME.xeij are the tables.
XEiJ is started as the baseline machine with the ROMs in keropi/; nothing of it is changed.
"""
import argparse
import concurrent.futures
import os
import re
import shutil
import struct
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Mcp  # noqa: E402
from regbase import DEFAULT_EXE, ROOT, RTC_EPOCH  # noqa: E402
from text_vram import MARKER, REQUEST, add_drivers, blank_disk, disk_image  # noqa: E402
from xeij_boot import BASELINE_ARGS, DEFAULT_JAR, DEFAULT_JAVA  # noqa: E402

GUEST = os.path.join(ROOT, "tests", "guest")
# Name of the program, marker, and what of the set-up is not the bare one.
GUESTS = {
    "text/console": ("CONS", {"keep_ask": True, "keep_history": True, "keep_drivers": True}),
    "text/plain": ("CONS", {"keep_ask": True, "keep_history": True, "keep_drivers": True}),
    "text/mode": ("MODE", {"keep_ask": True, "keep_history": True, "keep_drivers": True}),
    "graphic/draw": ("DRAW", {}), "font/ref": ("FREF", {}),
    "input/input": ("INPT", {"events": "input/events.txt"}),
    "dos/files": ("FILE", {}), "dos/misc": ("MISC", {"second": True}), "dos/names": ("NAME", {}),
    "dos/keys": ("KEYS", {"events": "dos/keys.txt"}), "state/state": ("STAT", {"events": "state/keys.txt"}),
    "state/input": ("INPT", {}), "review/vfs": ("WF41", {}), "mem/mem": ("MEM0", {}), "exec/exec": ("EXEC", {}),
    "load/load": ("LOAD", {}), "screen/expand": ("FKEY", {}), "screen/sprite": ("SPRT", {}), "screen/text": ("FTXT", {}),
    "screen/bound": ("BOUN", {}), "screen/kind": ("KIND", {}), "screen/device": ("DEVI", {}), "screen/free": ("FREE", {}),
    "hardware/devices": ("HARD", {}), "hardware/calls": ("CALL", {}), "hardware/define": ("DEFC", {}),
    "hardware/real": ("REAL", {}), "hardware/chain": ("CHAN", {}), "hardware/stack": ("STCK", {}),
    **{f"more/more{n}": (f"MOR{n}", {"second": True}) for n in range(1, 10)},
    **{f"reenter/reenter{n}": (f"REN{n}", {}) for n in range(1, 5)},
    **{f"sx/calls{n}": (f"SXW{n}", {}) for n in (1, 3, 5, 6)},
    "time/speed": ("SPED", {}), "time/ahead": ("AHAD", {}), "time/nest": ("NEST", {}),
    **{f"time/cost{n}": ("COST", {}) for n in range(1, 10)},
}


def privileged(program):
    """The program, but in supervisor mode from its start. XEiJ lets no other read below
    $2000, as the real machine, and px68k does. The start goes behind all that the program has."""
    base, entry, text, data, bss, moved = struct.unpack(">6I", program[4:28])
    end = text + data + bss + (text + data + bss) % 2
    # clr.l -(sp), _SUPER, addq.l #4,sp, and to the start through a4, which has its address anyway.
    begin = struct.pack(">6HiH", 0x42A7, 0xFF20, 0x588F, 0x49FA, 6, 0xD9FC, entry - base - (end + 14), 0x4ED4)
    head = program[:4] + struct.pack(">6I", base, base + end, text, end - text + len(begin), 0, moved) + program[28:64]
    return head + program[64:64 + text + data] + bytes(end - text - data) + begin + program[64 + text + data:]

# These go to user mode and back themselves, so they are run as they are.
OWN_WAY = ("screen/free", "hardware/chain", "screen/sprite",
           "hardware/stack", "reenter/", "sx/", "dos/names", "more/more1")


class Machine:
    """One of the two, with the same calls."""

    def __init__(self, kind, work, disk, extra=(), sram=None):
        self.xeij = kind == "xeij"
        roms = os.path.join(ROOT, "keropi")
        if self.xeij:
            command = [DEFAULT_JAVA, "-Djava.io.tmpdir=" + work, "-jar", DEFAULT_JAR, "-mcp", "-headless", "-mcp-layers=all", *BASELINE_ARGS,
                       "-iplrom=" + os.path.join(roms, "IPLROMXV.DAT"), "-cgrom=" + os.path.join(roms, "cgrom.dat"), "-hf0=none", *extra]
            if disk:
                command.append("-fd0=" + disk)
        else:
            keropi = os.path.join(work, "sys", "keropi")
            os.makedirs(keropi)
            shutil.copyfile(os.path.join(roms, "IPLROMXV.DAT"), os.path.join(keropi, "iplrom.dat"))
            shutil.copyfile(os.path.join(roms, "cgrom.dat"), os.path.join(keropi, "cgrom.dat"))
            if sram:
                shutil.copyfile(sram, os.path.join(keropi, "sram.dat"))
            os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
            command = [DEFAULT_EXE, "--mcp", "--no-window", "--mcp-layers", "all", "--system-dir", os.path.join(work, "sys"), disk]
        self.mcp = Mcp(command, cwd=work)
        self.mcp.initialize()

    def call(self, name, arguments=None):
        answer, failed = self.mcp.tool(name, arguments)
        if failed:
            raise RuntimeError(f"{name} {arguments}: {answer}")
        return answer

    def run(self, frames):
        self.call("arcl_run", {"frames": frames})

    def read(self, address, length):
        data = b""
        while len(data) < length:
            part = self.call("arcl_read_mem", {"address": address + len(data), "length": min(65536, length - len(data))})
            data += bytes.fromhex(part.get("hex", part["data"]))
        return data

    def long(self, address):
        return int.from_bytes(self.read(address, 4), "big")

    def key(self, name, action):
        self.call("arcl_key", {"key": key_of_xeij(name) if self.xeij else name, "action": action})

    def screen(self):
        """The lines of text there are, less the function keys."""
        if not self.xeij:
            return [str(self.call("arcl_registers"))[:200]]
        lines = self.call("arcl_read_console").get("lines", [])
        return [" ".join(line.split()) for line in lines[:31] if line.strip()]

    def close(self):
        self.mcp.close()


# The keys of tests/guest/*/*.txt by the number of the X68000.
SCANS = {"escape": 0x01, "return": 0x1D, "space": 0x35, "up": 0x3C, "left": 0x3B, "right": 0x3D, "down": 0x3E, "shift": 0x70, "lshift": 0x70,
         "ctrl": 0x71, **{f"f{n}": 0x62 + n for n in range(1, 11)}, **{str(n): n + 1 for n in range(1, 10)}, "0": 0x0B,
         **{letter: 0x11 + at for at, letter in enumerate("qwertyuiop")}, **{letter: 0x1E + at for at, letter in enumerate("asdfghjkl")},
         **{letter: 0x2A + at for at, letter in enumerate("zxcvbnm")}}
INDEX = {}


def key_of_xeij(name):
    """`arcl_key` of XEiJ takes the place of a key in a table of its source for its number.
    The first place, the key 1, cannot be given."""
    if not INDEX:
        path = os.path.join(os.path.dirname(DEFAULT_JAR), "xeij", "Keyboard.java")
        with open(path, encoding="utf-8", errors="replace") as handle:
            text = re.search(r'KBD_NORMAL_CODE = "((?:[^"\\]|\\.)*)"\.getBytes', handle.read()).group(1)
        codes = re.sub(r"\\([0-7]{1,3})|\\(.)|(.)", lambda one: chr(int(one[1], 8)) if one[1] else
                       {"b": "\b", "t": "\t", "n": "\n", "f": "\f", "r": "\r"}.get(one[2], one[2]) if one[2] else one[3], text)
        for at, code in enumerate(codes):
            INDEX.setdefault(ord(code) & 0x7F, at)
    return INDEX[SCANS[name.lower()]]


def both(name, frames, extra):
    """The two tables, or what is said instead of them, and why the one of XEiJ is not whole."""
    found = table("px68k", name, frames)
    if isinstance(found, str):
        return found, None, ""
    known, place = found
    found = table("xeij", name, frames, extra, place)
    if isinstance(found, str):
        return known, None, found
    return known, found[0], found[1] if isinstance(found[1], str) else ""


def table(kind, name, frames, extra=(), place=None):
    """What a guest has noted, and where. At `place`, if it stops before its end: a program
    in user mode may not touch the marker on XEiJ, but what it noted is still there."""
    marker, more = GUESTS[name]
    more = dict(more)
    second, script = more.pop("second", False), more.pop("events", None)
    events = []
    if script:
        with open(os.path.join(GUEST, script), encoding="ascii") as handle:
            events = [line.split() for line in handle if line.strip() and line[0] != "#"]
    work = tempfile.mkdtemp(prefix="xnrx_")
    try:
        with open(os.path.join(GUEST, name + ".x"), "rb") as handle:
            program = handle.read()
            image = disk_image(program if name.startswith(OWN_WAY) else privileged(program), "GUEST", False, **{"keep_ask": False, "keep_history": False, "keep_drivers": False, **more})
        add_drivers(image, [])
        disk = os.path.join(work, "guest.xdf")
        with open(disk, "wb") as handle:
            handle.write(image)
        machine = Machine(kind, work, disk, extra)
        try:
            if second:
                machine.run(400)
                path = os.path.join(work, "second.xdf")
                with open(path, "wb") as handle:
                    handle.write(blank_disk(image))
                machine.call("arcl_mount", {"action": "insert", "path": path, **({"drive": "fd1"} if machine.xeij else {})})
            done, stride = 0, 2 if events else 100
            for _ in range(0, frames, stride):
                machine.run(stride)
                asked = machine.long(REQUEST) if events else 0
                while asked <= 0xFFFF and done < min(asked, len(events)):
                    if events[done][0] in ("press", "release"):
                        machine.key(events[done][1], events[done][0])
                    elif events[done][0] == "move":
                        machine.call("arcl_mouse", {"action": "move", "dx": int(events[done][1]), "dy": int(events[done][2])})
                    else:
                        machine.call("arcl_mouse", {"action": events[done][0].split("-")[0], "button": events[done][1]})
                    machine.run(stride)
                    done += 1
                if machine.xeij and place and "バスエラー" in "".join(machine.screen()[-2:]):
                    break
                if machine.read(MARKER, 4) == marker.encode("ascii"):
                    place = machine.long(MARKER + 4), machine.long(MARKER + 8)
                    return machine.read(*place), place
            said = "stopped: " + " / ".join(machine.screen()[-3:])
            return (machine.read(*place), said) if place else said
        finally:
            machine.close()
    except RuntimeError as fault:
        return str(fault)[:300]
    finally:
        shutil.rmtree(work, ignore_errors=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", required=True)
    parser.add_argument("--frames", type=int, default=6000)
    parser.add_argument("--jobs", type=int, default=6)
    parser.add_argument("--xeij", action="append", default=[], metavar="-NAME=VALUE", help="one more parameter for XEiJ")
    parser.add_argument("names", nargs="*", default=[])
    args = parser.parse_args()
    os.makedirs(args.out, exist_ok=True)
    names = args.names or list(GUESTS)
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        for name, job in [(name, pool.submit(both, name, args.frames, args.xeij)) for name in names]:
            px68k, xeij, said = job.result()
            if said:
                print(f"{name}: XEiJ {said}", flush=True)
            for kind, found in (("px68k", px68k), ("xeij", xeij)):
                if isinstance(found, bytes):
                    with open(os.path.join(args.out, name.replace("/", "-") + "." + kind), "wb") as handle:
                        handle.write(found)
            if xeij is None:
                if isinstance(px68k, str):
                    print(f"{name}: px68k {px68k}", flush=True)
                continue
            if said:
                xeij = xeij.rstrip(b"\0")
                xeij += bytes(-len(xeij) % 4)
            places = [at for at in range(0, min(len(px68k), len(xeij)), 4) if px68k[at:at + 4] != xeij[at:at + 4]]
            print(f"{name}: {len(px68k)} and {len(xeij)} bytes, {len(places)} longs differ" + (f", the first {len(xeij)} compared" if said else "")
                  + "".join(f"\n    {at // 4}: {px68k[at:at + 4].hex()} {xeij[at:at + 4].hex()}" for at in places[:12]), flush=True)


if __name__ == "__main__":
    main()
