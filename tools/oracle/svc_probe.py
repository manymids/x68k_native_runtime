"""Run SVCRET.X and save the console text. Return values of the P1 calls."""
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
PROBE = os.path.join(ROOT, "tests", "guest", "svc", "svcret.x")


def main():
    parent = os.environ.get("TMP") or os.environ.get("TEMP")
    work = tempfile.mkdtemp(prefix="xnrsvc_", dir=parent)
    keropi = os.path.join(work, "sys", "keropi")
    os.makedirs(keropi)
    shutil.copyfile(IPL, os.path.join(keropi, "iplrom.dat"))
    shutil.copyfile(CG, os.path.join(keropi, "cgrom.dat"))
    image = bytearray(open(DISK, "rb").read())
    inject(image, open(PROBE, "rb").read(), "SVCRET  X  ")
    disk = os.path.join(work, "HUMAN302.XDF")
    open(disk, "wb").write(image)
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    cmd = [
        EXE,
        "--mcp",
        "--no-window",
        "--mcp-layers",
        "all",
        "--system-dir",
        os.path.join(work, "sys"),
        disk,
    ]
    mcp = Mcp(cmd, cwd=work)
    out = {}
    try:
        mcp.initialize()
        boot, err = mcp.tool("arcl_run", {"frames": 3000, "text_match": PROMPT})
        out["boot_error"] = err
        out["boot_frame"] = boot.get("frame") if isinstance(boot, dict) else None
        ran, err = mcp.tool("arcl_command", {"command": "svcret"})
        out["run_error"] = err
        out["console"] = ran.get("console") if isinstance(ran, dict) else None
        out["prompt"] = ran.get("prompt") if isinstance(ran, dict) else None
    finally:
        mcp.close()
    dest = os.path.join(ROOT, "reports", "raw", "svc-ret.json")
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    with open(dest, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=2)
    text = out.get("console") or ""
    start = text.rfind("RET")
    print(text[start:] if start >= 0 else text[-800:])


if __name__ == "__main__":
    main()
