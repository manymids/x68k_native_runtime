"""Run ABIPRB.X on a copy of HUMAN302 and save the console text.

The probe prints register snapshots around DOS _PRINT, IOCS _B_PUTC,
IOCS _B_PRINT, and DOS _EXIT. _EXIT does not return, so there is no after line.
"""
import json
import os
import shutil
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from inject_x import inject  # noqa: E402
from mcp_stdio import Mcp  # noqa: E402
from regbase import PROMPT, RTC_EPOCH, ROOT  # noqa: E402

EXE = os.path.join(ROOT, ".oracle", "arcl-build-nomcry", "arcl_windows_x68k.exe")
IPL = os.path.join(ROOT, "keropi", "IPLROMXV.DAT")
CG = os.path.join(ROOT, "keropi", "cgrom.dat")
DISK = os.path.join(ROOT, "HUMAN302.XDF")
PROBE = os.path.join(ROOT, "tests", "guest", "abi", "abiprb.x")


def main():
    parent = os.environ.get("TMP") or os.environ.get("TEMP")
    work = tempfile.mkdtemp(prefix="xnrabi_", dir=parent)
    keropi = os.path.join(work, "sys", "keropi")
    os.makedirs(keropi)
    shutil.copyfile(IPL, os.path.join(keropi, "iplrom.dat"))
    shutil.copyfile(CG, os.path.join(keropi, "cgrom.dat"))
    image = bytearray(open(DISK, "rb").read())
    inject(image, open(PROBE, "rb").read(), "ABIPRB  X  ")
    disk = os.path.join(work, "HUMAN302.XDF")
    open(disk, "wb").write(image)
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    cmd = [EXE, "--mcp", "--no-window", "--mcp-layers", "all",
           "--system-dir", os.path.join(work, "sys"), disk]
    mcp = Mcp(cmd, cwd=work)
    out = {"work": work}
    try:
        mcp.initialize()
        boot, err = mcp.tool("arcl_run", {"frames": 3000, "text_match": PROMPT})
        out["boot_error"] = err
        out["boot"] = boot
        ran, err = mcp.tool("arcl_command", {"command": "abiprb"})
        out["run_error"] = err
        out["run"] = ran
    finally:
        mcp.close()
    dest = os.path.join(ROOT, "reports", "raw", "abi-probe.json")
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    with open(dest, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=2)
    print("wrote", dest)


if __name__ == "__main__":
    main()
