"""M0 region counts for an empty exit and 64 _PRINT calls.

Uses the Musashi counter build. The region file is the whole session, so the
print cost is the difference. Disks stay in the temp directory.
"""
import json
import os
import shutil
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from inject_x import inject  # noqa: E402
from mcp_stdio import Mcp  # noqa: E402
from ratio_workload import parse_region  # noqa: E402
from regbase import PROMPT, RTC_EPOCH, ROOT  # noqa: E402

EXE = os.path.join(ROOT, ".oracle", "arcl-build-musashi", "arcl_windows_x68k.exe")
IPL = os.path.join(ROOT, "keropi", "IPLROMXV.DAT")
CG = os.path.join(ROOT, "keropi", "cgrom.dat")
DISK = os.path.join(ROOT, "HUMAN302.XDF")


def one(name, filename, xbytes, runs):
    out = []
    for index in range(runs):
        parent = os.environ.get("TMP") or os.environ.get("TEMP")
        work = tempfile.mkdtemp(prefix="xnrs_", dir=parent)
        try:
            keropi = os.path.join(work, "sys", "keropi")
            os.makedirs(keropi)
            shutil.copyfile(IPL, os.path.join(keropi, "iplrom.dat"))
            shutil.copyfile(CG, os.path.join(keropi, "cgrom.dat"))
            image = bytearray(open(DISK, "rb").read())
            inject(image, xbytes, filename)
            disk = os.path.join(work, "HUMAN302.XDF")
            open(disk, "wb").write(image)
            os.environ["PX68K_FORCE_MUSASHI"] = "1"
            os.environ["PX68K_REGION_COUNT"] = "1"
            os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
            mcp = Mcp(
                [EXE, "--mcp", "--no-window", "--mcp-layers", "all",
                 "--system-dir", os.path.join(work, "sys"), disk],
                cwd=work,
            )
            try:
                mcp.initialize()
                mcp.tool("arcl_run", {"frames": 3000, "text_match": PROMPT})
                t0 = time.perf_counter()
                ran, err = mcp.tool("arcl_command", {"command": name})
                wall_s = time.perf_counter() - t0
            finally:
                mcp.close()
            region_path = os.path.join(work, "px68k_region.txt")
            text = open(region_path, encoding="ascii").read()
            region = parse_region(text)
        finally:
            shutil.rmtree(work, ignore_errors=True)
        row = {
            "index": index + 1,
            "wall_s": wall_s,
            "command_error": err,
            "regions": region.get("regions"),
            "self_check": region.get("self_check"),
            "total_cycles": region.get("total_cycles"),
            "total_instr": region.get("total_instr"),
        }
        print(name, index + 1, "wall", round(wall_s, 3), "dos", region["regions"]["dos"]["cycles"],
              "iocs", region["regions"]["iocs"]["cycles"], "guest", region["regions"]["guest"]["cycles"],
              "err", err, flush=True)
        out.append(row)
    return out


def main():
    guest = os.path.join(ROOT, "tests", "guest", "print")
    report = {
        "empty": one("empty", "EMPTY   X  ", open(os.path.join(guest, "empty.x"), "rb").read(), 3),
        "sprint": one("sprint", "SPRINT  X  ", open(os.path.join(guest, "sprint.x"), "rb").read(), 3),
    }
    dest = os.path.join(ROOT, "reports", "raw", "p1-s-m0.json")
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    with open(dest, "w", encoding="utf-8", newline="\n") as f:
        json.dump(report, f, indent=1)
        f.write("\n")
    print("wrote", dest)


if __name__ == "__main__":
    main()
