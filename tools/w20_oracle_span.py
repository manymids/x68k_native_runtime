"""Sample the baseline oracle before the reset and across frames 3000..3040.

Follows the T-REG-001 procedure: run until the first `A>`, keep 80 frames from
that stop, reset, then run 3000 frames. Writes one JSON file. Does not touch
the baseline document.
"""

import hashlib
import json
import os
import shutil
import sys
import tempfile

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "oracle"))
from mcp_stdio import Mcp

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.path.join(ROOT, ".oracle", "arcl-build-nomcry", "arcl_windows_x68k.exe")
RAM = 2 * 1024 * 1024
SPAN = 0x9000


def tool(mcp, name, args=None):
    payload, err = mcp.tool(name, args)
    if err:
        raise RuntimeError(f"{name} failed: {payload}")
    return payload


def read_mem(mcp, address, length):
    data = tool(mcp, "arcl_read_mem", {"address": address, "length": length})["data"]
    return bytes.fromhex(data)


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "reports", "raw", "oracle-span.json")
    disk = os.path.join(ROOT, "HUMAN302.XDF")
    ipl = os.path.join(ROOT, "keropi", "IPLROMXV.DAT")
    cgrom = os.path.join(ROOT, "keropi", "cgrom.dat")
    os.environ["PX68K_RTC_EPOCH"] = "1767225600"
    work = tempfile.mkdtemp(prefix="arclspan_")
    try:
        keropi = os.path.join(work, "sys", "keropi")
        os.makedirs(keropi)
        shutil.copyfile(ipl, os.path.join(keropi, "iplrom.dat"))
        shutil.copyfile(cgrom, os.path.join(keropi, "cgrom.dat"))
        disk_copy = os.path.join(work, os.path.basename(disk))
        shutil.copyfile(disk, disk_copy)
        mcp = Mcp(
            [EXE, "--mcp", "--no-window", "--mcp-layers", "all",
             "--system-dir", os.path.join(work, "sys"), disk_copy],
            cwd=work,
        )
        try:
            mcp.initialize()
            first = tool(mcp, "arcl_run", {"frames": 3000, "text_match": "A>"})
            prompt_frame = int(first.get("frame", first.get("frames_used")))
            before = []
            for frame in range(prompt_frame, prompt_frame + 80):
                chunk = read_mem(mcp, 0, SPAN)
                before.append({
                    "frame": frame,
                    "sha256": hashlib.sha256(chunk).hexdigest(),
                    "hex": chunk.hex(),
                })
                if frame != prompt_frame + 79:
                    tool(mcp, "arcl_run", {"frames": 1})
            tool(mcp, "arcl_reset")
            tool(mcp, "arcl_run", {"frames": 3000})
            ram = b"".join(read_mem(mcp, addr, 65536) for addr in range(0, RAM, 65536))
            frames = []
            for frame in range(3000, 3041):
                chunk = read_mem(mcp, 0, SPAN)
                frames.append({"frame": frame, "sha256": hashlib.sha256(chunk).hexdigest(), "hex": chunk.hex()})
                if frame != 3040:
                    tool(mcp, "arcl_run", {"frames": 1})
            doc = {
                "prompt": first.get("matched_line"),
                "prompt_frame": prompt_frame,
                "ram_2mb_sha256": hashlib.sha256(ram).hexdigest(),
                "span": [0, SPAN],
                "before_reset": before,
                "frames": frames,
            }
            with open(out, "w", encoding="utf-8", newline="\n") as handle:
                json.dump(doc, handle)
                handle.write("\n")
            def hits(samples, address, value):
                return [item["frame"] for item in samples
                        if bytes.fromhex(item["hex"])[address] == value]

            print(json.dumps({
                "prompt_frame": doc["prompt_frame"],
                "ram_2mb_sha256": doc["ram_2mb_sha256"],
                "before_reset": len(before),
                "frames": len(frames),
                "9E1_40": hits(before, 0x9E1, 0x40),
                "8281_FF": hits(before, 0x8281, 0xFF),
                "CB9": sorted({bytes.fromhex(item["hex"])[0xCB9] for item in before}),
                "out": out,
            }))
        finally:
            mcp.close()
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
