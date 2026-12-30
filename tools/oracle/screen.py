"""Compare the pictures of XNR and of the oracle for the same devices.

    cargo build --release -p xnr-machine --example picture
    python tools/oracle/screen.py PICTURE.EXE [--cases N] [--seed N] [--keep DIR]

The guest of the oracle stands still in a loop. Both sides get the same writes
to the video devices, made from random numbers, and show two frames. Every dot
must be the same, but for the places where the oracle reads beside the picture
or is not one with itself: `slips` has them, and reports/p7-screen.md.
"""
import argparse
import os
import random
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Mcp  # noqa: E402
from regbase import DEFAULT_EXE, ROOT, RTC_EPOCH, tool  # noqa: E402

SHOT = 0xFFFFFFFF


def png_rows(path):
    """Width, height and the RGB rows of a PNG as the oracle writes it."""
    with open(path, "rb") as handle:
        data = handle.read()
    at, body = 8, b""
    while at < len(data):
        length, kind = struct.unpack(">I4s", data[at:at + 8])
        part = data[at + 8:at + 8 + length]
        if kind == b"IHDR":
            width, height = struct.unpack(">II", part[:8])
        elif kind == b"IDAT":
            body += part
        at += 12 + length
    raw, row = zlib.decompress(body), width * 3 + 1
    if any(raw[y * row] for y in range(height)):
        raise SystemExit(f"{path}: a filter that is not expected")
    return width, height, [raw[y * row + 1:(y + 1) * row] for y in range(height)]


def oracle_dots(path):
    """The same in RGB565, a tuple for each line."""
    width, height, rows = png_rows(path)
    return width, height, [tuple([(red & 0xF8) << 8 | (green & 0xFC) << 3 | blue >> 3
                                  for red, green, blue in zip(row[::3], row[1::3], row[2::3])]) for row in rows]


def xnr_dots(path):
    with open(path, "rb") as handle:
        data = handle.read()
    width, height = struct.unpack(">HH", data[:4])
    dots = struct.unpack(f">{width * height}H", data[4:])
    return width, height, [dots[y * width:(y + 1) * width] for y in range(height)]


def words(rnd, count, zeros):
    return b"".join(struct.pack(">H", 0 if rnd.random() < zeros else rnd.randrange(0x10000))
                    for _ in range(count))


def cells(rnd, count, zeros):
    """Bytes of two dots, some of them 0."""
    dot = lambda: 0 if rnd.random() < zeros else rnd.randrange(16)  # noqa: E731
    return bytes(dot() << 4 | dot() for _ in range(count))


def memory(rnd):
    """What stays the same for all cases."""
    yield 0xE80028, b"\x03"
    yield 0xE8002A, b"\x00\x00"
    yield 0xC00000, cells(rnd, 0x80000, 0.4)
    yield 0xE00000, bytes(rnd.randrange(256) & rnd.randrange(256) for _ in range(0x80000))
    yield 0xEB8000, cells(rnd, 0x4000, 0.5) + words(rnd, 0x2000, 0.2)


def case(rnd):
    """One set of registers, and the writes that make it."""
    crtc = {}
    start = rnd.choice([28, 12, 5, 20, 24])
    crtc[0x04], crtc[0x06] = start, start + rnd.choice([32, 32, 64, 64, 96, 48, 40])
    top = rnd.choice([40, 40, 16, 32, 41])
    crtc[0x08], crtc[0x0C] = 567, top
    crtc[0x0E] = top + rnd.choice([512, 512, 480, 240, 256, 424])
    mode = rnd.choice([0x10, 0x11, 0x15, 0x16, 0x00, 0x01, 0x05, 0x04, 0x1C, 0x1D])
    for at in range(0x14, 0x28, 2):
        crtc[at] = rnd.choice([0, 0, rnd.randrange(1024)])
    low = rnd.choice([0, 0, 1, 2, 3, 4])
    order = rnd.randrange(64)
    pages = rnd.choice([0xE4, 0x4E, rnd.randrange(256)])
    special = rnd.choice([0, 0, 0x10, 0x14, 0x18, 0x1C, 0x1D, 0x1E, 0x1F, 0x5C, rnd.randrange(128)])
    shown = rnd.choice([0x7F, 0x6F, 0x2F, 0x4F, rnd.randrange(128)])
    size = rnd.choice([0, 0, 1, 1, 2]) | rnd.choice([0x10, 0x14, 0x00, 0x04])
    late, right = rnd.choice([(top, start + 4), (top, start + 4), (rnd.randrange(64), rnd.randrange(64))])
    bg = [rnd.randrange(1024) for _ in range(4)]
    plane = rnd.choice([0x09, 0x39, 0x0F, 0x11, rnd.randrange(64)])
    shape = {"start": start, "text": crtc[0x14], "width": min(800, (crtc[0x06] - start) * 8), "mode": mode, "low": low, "order": order,
             "pages": pages, "special": special, "shown": shown, "size": size, "right": right, "plane": plane,
             "scroll": [crtc[at] for at in range(0x18, 0x28, 4)], "down": [crtc[at] for at in range(0x1A, 0x28, 4)]}
    writes = [(0xE80000 + at, struct.pack(">H", value)) for at, value in crtc.items()]
    writes.append((0xE80029, bytes([mode])))
    # The oracle takes the colours of a first page of 65536 from other places of
    # the palette, so give it one colour there.
    single = low == 3 and special & 0x14 == 0x14
    writes.append((0xE82000, bytes([rnd.randrange(256)]) * 512 if single else words(rnd, 256, 0.1)))
    writes.append((0xE82200, words(rnd, 256, 0.1)))
    writes += [(0xE82400, bytes([0, low])), (0xE82500, bytes([order, pages])), (0xE82600, bytes([special, shown]))]
    writes.append((0xEB0810, bytes([0, size])))
    writes += [(0xEB080D, bytes([right])), (0xEB080F, bytes([late]))]
    writes.append((0xEB0808, bytes([2, plane])))
    # The oracle cuts a scroll when it is written, so write one that differs first.
    writes.append((0xEB0800, struct.pack(">4H", *(value ^ 0xFFFF for value in bg))))
    writes.append((0xEB0800, struct.pack(">4H", *bg)))
    sprites = b""
    for _ in range(128):
        sprites += struct.pack(">4H", rnd.randrange(900), rnd.randrange(560), rnd.randrange(0x10000), rnd.randrange(4))
    writes.append((0xEB0000, sprites))
    # A change of the contrast makes the oracle draw every line again.
    writes.append((0xE8E001, b"\x07"))
    writes.append((0xE8E001, bytes([rnd.choice([15, 14, 8, 1, 0])])))
    return shape, writes


def slips(shape):
    """Columns that the oracle gets wrong, or None when it is all of them."""
    low, special, shown = shape["low"], shape["special"], shape["shown"]
    apart = special & 0x14 == 0x14
    wrong = set()
    width = shape["width"]
    if shown & 0x20 and shape["order"] >> 4 < shape["order"] >> 2 & 3 and shape["text"] + width > 1024:
        wrong.add(width - 1)  # Past the end of the text, the last dot stays as it was.
    if low == 4:
        if apart and shown & 0x10:
            # The large page does not go on to its right half.
            wrong.update(range(512 - shape["scroll"][0] % 512, width))
        return wrong if not large_background(shape) else None
    if low == 0:
        used = [shape["pages"] >> place * 2 & 3 for place in range(4) if shown >> place & 1]
        # The last column of a page of 16 colours is of the line before.
        wrong.update(511 - shape["scroll"][page] % 512 for page in used)
        if special & 0x1E == 0x1E and shown & 3 == 3 and shown & 12 and shape["pages"] >> 2 & 1:
            return None  # A blend is looked up in the palette, beyond its end.
    else:
        used = [0, 1, 2, 3]
    if low in (1, 2) and shown & 5 == 5 and special & 0x10 and (special & 0x1E == 0x1E or special & 0x1D == 0x1D):
        # Under a blend the high half of a page of 256 colours loses its own scroll.
        back = 0 if shape["pages"] & 3 > shape["pages"] >> 4 & 3 else 2
        if any((shape[way][back] - shape[way][back + 1]) % 512 for way in ("scroll", "down")):
            return None
    # A page is turned round once only.
    wrong.update(x for page in used for x in range(1024 - shape["scroll"][page] % 512, width))
    return wrong if not large_background(shape) else None


def large_background(shape):
    """Cells of 16 dots in front of the text do not move with the sprites."""
    return (shape["size"] & 3 == 1 and shape["plane"] & 1 and shape["shown"] & 0x40
            and shape["order"] >> 4 < shape["order"] >> 2 & 3 and shape["right"] != shape["start"] + 4)


class Oracle:
    def __init__(self):
        self.work = tempfile.mkdtemp(prefix="xnrscreen_")
        os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
        keropi = os.path.join(self.work, "sys", "keropi")
        os.makedirs(keropi)
        shutil.copyfile(os.path.join(ROOT, "keropi", "IPLROMXV.DAT"), os.path.join(keropi, "iplrom.dat"))
        shutil.copyfile(os.path.join(ROOT, "keropi", "cgrom.dat"), os.path.join(keropi, "cgrom.dat"))
        self.mcp = Mcp([DEFAULT_EXE, "--mcp", "--no-window", "--mcp-layers", "all",
                        "--system-dir", os.path.join(self.work, "sys")], cwd=self.work)
        self.mcp.initialize()
        tool(self.mcp, "arcl_run", {"frames": 300})
        self.write(0x4000, b"\x60\xfe")  # bra.s to itself
        tool(self.mcp, "arcl_write_registers", {"sr": 0x2700, "pc": 0x4000})

    def write(self, address, data):
        if 0xEB0000 <= address < 0xEC0000 and len(data) > 1:
            # The tool writes bytes, and the sprite controller takes a lone byte
            # into both halves of a word. So let the guest copy words.
            self.write(0x10000, data)
            code = "207c00010000" + "227c" + f"{address:08x}" + "303c" + f"{len(data) // 2 - 1:04x}"
            tool(self.mcp, "arcl_write_mem", {"address": 0x4100, "data": code + "32d8" + "51c8fffc" + "60fe"})
            tool(self.mcp, "arcl_write_registers", {"pc": 0x4100})
            tool(self.mcp, "arcl_run", {"frames": 1 + len(data) // 8192})
            return
        for at in range(0, len(data), 8192):
            tool(self.mcp, "arcl_write_mem", {"address": address + at, "data": data[at:at + 8192].hex()})

    def shot(self, path):
        tool(self.mcp, "arcl_run", {"frames": 2})
        tool(self.mcp, "arcl_screenshot", {"path": path, "inline": False})

    def close(self):
        self.mcp.close()
        shutil.rmtree(self.work, ignore_errors=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("picture")
    parser.add_argument("--cases", type=int, default=200)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--keep", help="leave the pictures here")
    parser.add_argument("--again", action="store_true", help="take the oracle's pictures from --keep, of the same seed and cases")
    args = parser.parse_args()
    rnd = random.Random(args.seed)
    out = os.path.abspath(args.keep) if args.keep else tempfile.mkdtemp(prefix="xnrscreen_")
    os.makedirs(out, exist_ok=True)
    try:
        fixed = list(memory(rnd))
        cases = [case(rnd) for _ in range(args.cases)]
        with open(os.path.join(out, "writes"), "wb") as handle:
            for writes in [fixed] + [writes + [(SHOT, b"")] for _, writes in cases]:
                for address, data in writes:
                    handle.write(struct.pack(">II", address, len(data)) + data)
        done = subprocess.run([os.path.abspath(args.picture), os.path.join(out, "writes"), out],
                              capture_output=True, text=True, check=True)
        print(done.stdout.strip())
        if not args.again:
            oracle = Oracle()
            try:
                for address, data in fixed:
                    oracle.write(address, data)
                for number, (_, writes) in enumerate(cases):
                    for address, data in writes:
                        oracle.write(address, data)
                    oracle.shot(os.path.join(out, f"{number}.png"))
            finally:
                oracle.close()
        same = skipped = columns = 0
        for number, (shape, _) in enumerate(cases):
            wrong = slips(shape)
            if wrong is None:
                skipped += 1
                continue
            left = oracle_dots(os.path.join(out, f"{number}.png"))
            right = xnr_dots(os.path.join(out, f"{number}.565"))
            if left[:2] != right[:2]:
                print(f"{number}: size {left[:2]} {right[:2]} {shape}")
                continue
            columns += len([x for x in wrong if x < left[0]])
            differ = [(x, y) for y in range(left[1]) if left[2][y] != right[2][y]
                      for x in range(left[0]) if left[2][y][x] != right[2][y][x] and x not in wrong]
            if differ:
                x, y = differ[0]
                print(f"{number}: {len(differ)} dots, first ({x},{y}) oracle {left[2][y][x]:04x} "
                      f"xnr {right[2][y][x]:04x} { {k: hex(v) if isinstance(v, int) else v for k, v in shape.items()} }")
            else:
                same += 1
        print(f"{same} of {len(cases) - skipped} the same; {skipped} left out, {columns} columns left out")
        return 0 if same == len(cases) - skipped else 1
    finally:
        if not args.keep:
            shutil.rmtree(out, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
