"""Run one .X on run68x, v68 and the primary oracle (M0) and diff the outputs (W0.2-d).

The .X is copied into a copy of the baseline disk with xdf_put.py, the oracle boots to A>
from a fresh system directory (no SRAM), and the program is started with arcl_command.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile

from mcp_stdio import Mcp
from regbase import DEFAULT_EXE, PROMPT, ROOT, RTC_EPOCH, tool
from xdf_put import Fat12Image, short_name

RUN68X = os.path.join(ROOT, ".oracle", "run68x-build", "Release", "run68.exe")
V68 = os.path.join(ROOT, ".oracle", "src", "v68", "v68.exe")
MINGW_BIN = r"C:\msys64\mingw64\bin"


def normalize(text):
    lines = [ln.rstrip() for ln in text.replace("\r\n", "\n").replace("\r", "\n").split("\n")]
    return [ln for ln in lines if ln]


def run_host(exe, xfile):
    env = dict(os.environ)
    env["PATH"] = MINGW_BIN + os.pathsep + env.get("PATH", "")
    p = subprocess.run([exe, os.path.basename(xfile)], cwd=os.path.dirname(xfile),
                       capture_output=True, timeout=60, env=env)
    out = p.stdout.decode("cp932", "replace") + p.stderr.decode("cp932", "replace")
    return {"exit_code": p.returncode, "lines": normalize(out)}


def run_m0(exe, iplrom, cgrom, disk, xfile, shot=None):
    work = tempfile.mkdtemp(prefix="arclhle_")
    try:
        keropi = os.path.join(work, "sys", "keropi")
        os.makedirs(keropi)
        shutil.copyfile(iplrom, os.path.join(keropi, "iplrom.dat"))
        shutil.copyfile(cgrom, os.path.join(keropi, "cgrom.dat"))
        disk_copy = os.path.join(work, os.path.basename(disk))
        with open(disk, "rb") as f:
            img = Fat12Image(f.read())
        with open(xfile, "rb") as f:
            img.put(short_name(xfile), f.read())
        with open(disk_copy, "wb") as f:
            f.write(img.d)

        cmd = [exe, "--mcp", "--no-window", "--mcp-layers", "all",
               "--system-dir", os.path.join(work, "sys"), disk_copy]
        mcp = Mcp(cmd, cwd=work)
        try:
            mcp.initialize()
            boot = tool(mcp, "arcl_run", {"frames": 3000, "text_match": PROMPT})
            name = os.path.splitext(os.path.basename(xfile))[0].upper()
            payload, err = mcp.tool("arcl_command", {"command": name})
            timed_out = bool(err)
            after = (not err and payload.get("text")) or tool(mcp, "arcl_console_read").get("text", "")
            if timed_out and shot:
                tool(mcp, "arcl_screenshot", {"path": shot, "inline": False})
        finally:
            mcp.close()
        lines = normalize(after)
        cmd_rows = [i for i, ln in enumerate(lines) if ln.startswith(PROMPT) and name in ln.upper()]
        start = cmd_rows[-1] + 1 if cmd_rows else 0
        end = next((i for i in range(start, len(lines)) if lines[i].startswith(PROMPT)), len(lines))
        return {"boot_stop": boot.get("stop_reason"), "returned_to_prompt": not timed_out,
                "lines": lines[start:end]}
    finally:
        shutil.rmtree(work, ignore_errors=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("xfile")
    ap.add_argument("--disk", default=os.path.join(ROOT, "HUMAN302.XDF"))
    ap.add_argument("--iplrom", default=os.path.join(ROOT, "keropi", "IPLROMXV.DAT"))
    ap.add_argument("--cgrom", default=os.path.join(ROOT, "keropi", "cgrom.dat"))
    ap.add_argument("--exe", default=DEFAULT_EXE)
    ap.add_argument("--out")
    a = ap.parse_args()

    xfile = os.path.abspath(a.xfile)
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    result = {
        "xfile": os.path.relpath(xfile, ROOT).replace("\\", "/"),
        "run68x": run_host(RUN68X, xfile),
        "v68": run_host(V68, xfile),
        "m0": run_m0(a.exe, a.iplrom, a.cgrom, a.disk, xfile,
                     shot=os.path.splitext(os.path.abspath(a.out))[0] + "_m0_timeout.png" if a.out else None),
    }
    text = json.dumps(result, ensure_ascii=False, indent=1)
    if a.out:
        with open(a.out, "w", encoding="utf-8", newline="\n") as f:
            f.write(text + "\n")
    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
