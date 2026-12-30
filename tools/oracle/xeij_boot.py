"""Boot the XEiJ ARCL oracle headless under the XNR baseline configuration.

Runs XEiJ for the requested frame counts, saves a PNG at each count, and prints
a JSON summary (status, IPLROM version bytes, console text) on stdout.
"""
import argparse
import json
import os
import shutil
import sys
import tempfile

from mcp_stdio import Mcp

DEFAULT_JAVA = r"C:\jdk-26.0.1\bin\java.exe"
DEFAULT_JAR = r"E:\windows_xeij_mcp\XEiJ_0261008\XEiJ.jar"

# XEiJ defaults to the Hybrid model (IPLROM 1.6, 33.3MHz, 68882); pin the XNR baseline instead.
BASELINE_ARGS = [
    "-config=default",
    "-model=XVI",
    "-mpu=68000",
    "-clock=10",
    "-memory=2",
    "-iplrom16=off",
    "-copro0=0",
]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("disk")
    ap.add_argument("--frames", default="600,1500,3000")
    ap.add_argument("--out", required=True, help="output directory for PNGs")
    ap.add_argument("--cgrom", help="CGROM image (default: XEiJ built-in CGROM_XEiJ.DAT)")
    ap.add_argument("--java", default=DEFAULT_JAVA)
    ap.add_argument("--jar", default=DEFAULT_JAR)
    ap.add_argument("--extra", action="append", default=[], help="additional XEiJ parameter")
    a = ap.parse_args()

    os.makedirs(a.out, exist_ok=True)
    work = tempfile.mkdtemp(prefix="xeij_")
    disk = os.path.join(work, os.path.basename(a.disk))
    shutil.copyfile(a.disk, disk)

    params = list(BASELINE_ARGS)
    if a.cgrom:
        params.append("-cgrom=" + os.path.abspath(a.cgrom))
    params += a.extra
    params.append("-fd0=" + disk)
    cmd = [a.java, "-jar", a.jar, "-mcp", "-headless", "-mcp-layers=all"] + params

    mcp = Mcp(cmd, cwd=work)
    result = {"cmd": cmd, "shots": []}
    try:
        mcp.initialize()
        done = 0
        for f in sorted(int(x) for x in a.frames.split(",")):
            mcp.tool("arcl_run", {"frames": f - done})
            done = f
            png = os.path.abspath(os.path.join(a.out, f"xeij_f{f}.png"))
            mcp.tool("arcl_screenshot", {"path": png, "inline": False})
            result["shots"].append(png)
        result["status"] = mcp.tool("arcl_status")[0]
        result["iplrom_ver"] = mcp.tool("arcl_read_mem", {"address": "0xFF0008", "length": 8})[0]
        result["console"] = mcp.tool("arcl_read_console")[0]
    finally:
        mcp.close()
        result["stderr_tail"] = mcp.stderr[-15:]
        shutil.rmtree(work, ignore_errors=True)
    json.dump(result, sys.stdout, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
