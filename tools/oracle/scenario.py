"""Run a script of input (crates/xnr-kernel/src/scenario.rs) on the oracle and
save each snapshot's regions as NAME-REGION.bin, as `xnr scenario` does.

    python tools/oracle/scenario.py --disk DISK --script SCRIPT --out DIR

The disk is used as it is, on a copy, and so is the one of --second in drive B.
"""
import argparse
import os
import shutil
import struct
import sys
import tempfile
import wave

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Mcp  # noqa: E402
from regbase import DEFAULT_EXE, ROOT, RTC_EPOCH  # noqa: E402

REGIONS = [("work", 0x800, 0x500), ("text", 0xE00000, 0x80000), ("graphic", 0xC00000, 0x80000),
           ("video", 0xE82000, 0x800), ("sprite", 0xEB0000, 0x820), ("pcg", 0xEB8000, 0x8000)]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--disk", required=True)
    parser.add_argument("--second", help="the disk in drive B")
    parser.add_argument("--script", required=True)
    parser.add_argument("--sram", help="the SRAM to start with, for a hard disk")
    parser.add_argument("--keep", help="write the disk here as it is at the end")
    parser.add_argument("--out", required=True)
    parser.add_argument("--picture", action="store_true", help="save NAME-picture.png as well")
    parser.add_argument("--still", action="store_true",
                        help="save NAME-still.png, the picture when the guest stops there, and the writes that make it")
    parser.add_argument("--sound", help="save what is heard during the steps of `run` as this .wav")
    args = parser.parse_args()
    with open(args.script, encoding="utf-8") as handle:
        steps = [line.split() for line in handle if line.split() and not line.startswith("#")]
    os.makedirs(args.out, exist_ok=True)
    work = tempfile.mkdtemp(prefix="xnrsc_")
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    try:
        keropi = os.path.join(work, "sys", "keropi")
        os.makedirs(keropi)
        shutil.copyfile(os.path.join(ROOT, "keropi", "IPLROMXV.DAT"), os.path.join(keropi, "iplrom.dat"))
        shutil.copyfile(os.path.join(ROOT, "keropi", "cgrom.dat"), os.path.join(keropi, "cgrom.dat"))
        if args.sram:
            shutil.copyfile(args.sram, os.path.join(keropi, "sram.dat"))
        disk = os.path.join(work, "guest" + (os.path.splitext(args.disk)[1] or ".xdf"))
        shutil.copyfile(args.disk, disk)
        mcp = Mcp([DEFAULT_EXE, "--mcp", "--no-window", "--mcp-layers", "all",
                   "--system-dir", os.path.join(work, "sys"), disk], cwd=work)
        try:
            mcp.initialize()

            def call(name, arguments):
                result, failed = mcp.tool(name, arguments)
                if failed:
                    raise SystemExit(f"{name} {arguments}: {result}")
                return result

            def read(address, length):
                data = b""
                while len(data) < length:
                    part = call("arcl_read_mem", {"address": address + len(data),
                                                  "length": min(65536, length - len(data))})
                    data += bytes.fromhex(part["data"])
                return data

            def still(name):
                """The devices without a guest that changes them while they are shown."""
                call("arcl_save_state", {"slot": 0})
                call("arcl_write_mem", {"address": 0x4000, "data": "60fe"})  # bra.s to itself
                call("arcl_write_registers", {"sr": 0x2700, "pc": 0x4000})
                call("arcl_run", {"frames": 3})
                path = os.path.abspath(os.path.join(args.out, f"{name}-still.png"))
                call("arcl_screenshot", {"path": path, "inline": False})
                crtc = bytes.fromhex(call("arcl_video", {})["crtc"]["regs"].removeprefix("0x"))
                call("arcl_write_mem", {"address": 0xE80028, "data": "03"})
                writes = [(0xE80000, crtc[:0x28] + b"\x03" + crtc[0x29:0x2A] + b"\0\0")]
                writes += [(address, read(address, length)) for address, length in
                           [(0xC00000, 0x80000), (0xE00000, 0x80000), (0xE82000, 0x402), (0xE82500, 2), (0xE82600, 2),
                            (0xEB0810, 2), (0xEB0000, 0x400), (0xEB0800, 0x12), (0xEB8000, 0x8000), (0xE8E001, 1)]]
                with open(os.path.join(args.out, f"{name}-still.writes"), "wb") as handle:
                    for address, data in writes:
                        handle.write(struct.pack(">II", address, len(data)) + data)
                call("arcl_load_state", {"slot": 0})

            if args.second:
                # What is put in before the machine has started is forgotten.
                call("arcl_run", {"frames": 400})
                second = os.path.join(work, "second.xdf")
                shutil.copyfile(args.second, second)
                call("arcl_mount", {"action": "insert", "path": second})
            heard = []
            joy_held = {0: set(), 1: set()}
            for step in steps:
                kind = step[0]
                if kind == "run":
                    left = int(step[1])
                    while left:
                        if args.sound:
                            call("arcl_audio_record", {"action": "start"})
                        call("arcl_run", {"frames": min(left, 1000)})
                        if args.sound:
                            path = os.path.join(work, "part.wav")
                            call("arcl_audio_record", {"action": "stop", "path": path})
                            with wave.open(path, "rb") as part:
                                heard.append(part.readframes(part.getnframes()))
                        left -= min(left, 1000)
                elif kind == "snap":
                    for region, address, length in REGIONS:
                        with open(os.path.join(args.out, f"{step[1]}-{region}.bin"), "wb") as handle:
                            handle.write(read(address, length))
                    if args.picture:
                        path = os.path.abspath(os.path.join(args.out, f"{step[1]}-picture.png"))
                        call("arcl_screenshot", {"path": path, "inline": False})
                    if args.still:
                        still(step[1])
                elif kind in ("press", "release"):
                    call("arcl_key", {"key": step[1], "action": kind})
                elif kind == "tap":
                    for action in ("press", "release"):
                        call("arcl_key", {"key": step[1], "action": action})
                        call("arcl_run", {"frames": 2})
                elif kind == "move":
                    call("arcl_mouse", {"action": "move", "dx": int(step[1]), "dy": int(step[2])})
                elif kind in ("press-button", "release-button"):
                    call("arcl_mouse", {"action": kind.split("-")[0], "button": step[1]})
                elif kind == "joystick":
                    port = int(step[1])
                    want = set(step[2:])
                    prev = joy_held.setdefault(port, set())
                    for btn in sorted(prev - want):
                        call("arcl_joypad", {"port": port, "button": btn, "action": "release"})
                    for btn in sorted(want - prev):
                        call("arcl_joypad", {"port": port, "button": btn, "action": "press"})
                    joy_held[port] = want
                else:
                    raise SystemExit(f"unknown step {step}")
            if args.sound:
                with wave.open(args.sound, "wb") as out:
                    out.setparams((2, 2, 44100, 0, "NONE", None))
                    out.writeframes(b"".join(heard))
        finally:
            mcp.close()
        if args.keep:
            shutil.copyfile(disk, args.keep)
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
