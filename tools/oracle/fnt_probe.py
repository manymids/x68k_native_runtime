"""Run FNTADR.X and print the console tail."""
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
PROBE = os.path.join(ROOT, "tests", "guest", "font", "fntadr.x")


def main():
    parent = os.environ.get("TMP") or os.environ.get("TEMP")
    work = tempfile.mkdtemp(prefix="xnrfnt_", dir=parent)
    keropi = os.path.join(work, "sys", "keropi")
    os.makedirs(keropi)
    shutil.copyfile(IPL, os.path.join(keropi, "iplrom.dat"))
    shutil.copyfile(CG, os.path.join(keropi, "cgrom.dat"))
    image = bytearray(open(DISK, "rb").read())
    inject(image, open(PROBE, "rb").read(), "FNTADR  X  ")
    disk = os.path.join(work, "HUMAN302.XDF")
    open(disk, "wb").write(image)
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    cmd = [
        EXE, "--mcp", "--no-window", "--mcp-layers", "all",
        "--system-dir", os.path.join(work, "sys"), disk,
    ]
    mcp = Mcp(cmd, cwd=work)
    try:
        mcp.initialize()
        mcp.tool("arcl_run", {"frames": 3000, "text_match": PROMPT})
        ran, err = mcp.tool("arcl_command", {"command": "fntadr"})
        text = (ran.get("console") if isinstance(ran, dict) else "") or ""
        start = text.rfind("FNT")
        print(text[start:] if start >= 0 else text[-500:])
        print("err", err, "prompt", ran.get("prompt") if isinstance(ran, dict) else None)
    finally:
        mcp.close()


if __name__ == "__main__":
    main()
