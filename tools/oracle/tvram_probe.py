"""Draw A at text row 10 and print the TVRAM bytes of that cell."""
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
PROBE = os.path.join(ROOT, "tests", "guest", "font", "tvcell.x")
PLANE = 0x20000


def read_mem(mcp, addr, length):
    parts = []
    left = length
    at = addr
    while left:
        step = min(left, 65536)
        got, err = mcp.tool("arcl_read_mem", {"address": f"0x{at:X}", "length": step})
        if err:
            raise SystemExit(err)
        parts.append(bytes.fromhex(got["data"]))
        at += step
        left -= step
    return b"".join(parts)


def cell_bytes(plane, x, y):
    out = []
    col = (x >> 3) & 0x7F
    for row in range(16):
        addr = (y + row) * 128 + col
        out.append(plane[addr])
    return bytes(out)


def main():
    glyph = open(CG, "rb").read()[0x3A800 + 0x41 * 16 : 0x3A800 + 0x41 * 16 + 16]
    bold = bytes((b | (b >> 1)) & 0xFF for b in glyph)
    parent = os.environ.get("TMP") or os.environ.get("TEMP")
    work = tempfile.mkdtemp(prefix="xnrtv_", dir=parent)
    keropi = os.path.join(work, "sys", "keropi")
    os.makedirs(keropi)
    shutil.copyfile(IPL, os.path.join(keropi, "iplrom.dat"))
    shutil.copyfile(CG, os.path.join(keropi, "cgrom.dat"))
    image = bytearray(open(DISK, "rb").read())
    inject(image, open(PROBE, "rb").read(), "TVCELL  X  ")
    disk = os.path.join(work, "HUMAN302.XDF")
    open(disk, "wb").write(image)
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    mcp = Mcp(
        [EXE, "--mcp", "--no-window", "--mcp-layers", "all",
         "--system-dir", os.path.join(work, "sys"), disk],
        cwd=work,
    )
    try:
        mcp.initialize()
        mcp.tool("arcl_run", {"frames": 3000, "text_match": PROMPT})
        ran, err = mcp.tool("arcl_command", {"command": "tvcell"})
        text = (ran.get("console") if isinstance(ran, dict) else "") or ""
        print(text[-200:].replace("\r", ""))
        print("err", err)
        planes = [read_mem(mcp, 0xE00000 + n * PLANE, PLANE) for n in range(4)]
    finally:
        mcp.close()

    hits = []
    for y in range(0, 1024 - 16):
        for col in range(128):
            x = col * 8
            got = cell_bytes(planes[0], x, y)
            kind = None
            if got == glyph:
                kind = "plain0"
            elif got == bold:
                kind = "bold0"
            else:
                continue
            others = [cell_bytes(planes[n], x, y).hex() for n in range(4)]
            hits.append((kind, x, y, others))
            if len(hits) >= 8:
                break
        if len(hits) >= 8:
            break
    print("glyph", glyph.hex())
    print("bold", bold.hex())
    for hit in hits:
        print(hit[0], "x", hit[1], "y", hit[2])
        for n, row in enumerate(hit[3]):
            print(" plane", n, row)


if __name__ == "__main__":
    main()
