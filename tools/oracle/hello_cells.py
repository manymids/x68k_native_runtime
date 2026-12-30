"""Find the hello glyphs on M0 text VRAM after running hello with no redirect."""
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
PROBE = os.path.join(ROOT, "tests", "guest", "hello", "hello.x")
PLANE = 0x20000


def read_mem(mcp, addr, length):
    parts = []
    left = length
    at = addr
    while left:
        step = min(left, 65536)
        got, err = mcp.tool("arcl_read_mem", {"address": f"0x{at:X}", "length": step})
        if err:
            raise SystemExit(repr(got))
        parts.append(bytes.fromhex(got["data"]))
        at += step
        left -= step
    return b"".join(parts)


def cell(plane, col, row):
    y = row * 16
    out = []
    for line in range(16):
        out.append(plane[(y + line) * 128 + col])
    return bytes(out)


def main():
    cg = open(CG, "rb").read()
    want = [cg[0x3A800 + code * 16: 0x3A800 + code * 16 + 16] for code in b"hello"]
    parent = os.environ.get("TMP") or os.environ.get("TEMP")
    work = tempfile.mkdtemp(prefix="xnrhello_", dir=parent)
    keropi = os.path.join(work, "sys", "keropi")
    os.makedirs(keropi)
    shutil.copyfile(IPL, os.path.join(keropi, "iplrom.dat"))
    shutil.copyfile(CG, os.path.join(keropi, "cgrom.dat"))
    image = bytearray(open(DISK, "rb").read())
    inject(image, open(PROBE, "rb").read(), "HELLO   X  ")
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
        ran, err = mcp.tool("arcl_command", {"command": "hello"})
        text = (ran.get("console") if isinstance(ran, dict) else "") or ""
        print(text[-300:].replace("\r", ""))
        print("err", err)
        planes = [read_mem(mcp, 0xE00000 + n * PLANE, PLANE) for n in range(3)]
    finally:
        mcp.close()
    raw = os.path.join(ROOT, "reports", "raw")
    os.makedirs(raw, exist_ok=True)
    for n, plane in enumerate(planes):
        open(os.path.join(raw, "hello-plane%d.bin" % n), "wb").write(plane)

    table = {}
    for code in range(256):
        glyph = cg[0x3A800 + code * 16: 0x3A800 + code * 16 + 16]
        table.setdefault(glyph, code)

    def glyph_at(plane, col, y):
        return bytes(plane[((y + line) & 1023) * 128 + col] for line in range(16))

    letter_a = cg[0x3A800 + 0x41 * 16: 0x3A800 + 0x41 * 16 + 16]
    a_hits = 0
    shown = 0
    for y in range(1024):
        for col in range(128):
            if glyph_at(planes[0], col, y) != letter_a:
                continue
            a_hits += 1
            if shown >= 4:
                continue
            shown += 1
            chars = []
            for i in range(16):
                got = glyph_at(planes[0], (col + i) & 127, y)
                code = table.get(got)
                chars.append(chr(code) if code is not None and 32 <= code < 127 else ("." if code is None else "#"))
            print("A at", col, y, "".join(chars))
    print("A hits", a_hits)
    print("h", want[0].hex())


if __name__ == "__main__":
    main()
