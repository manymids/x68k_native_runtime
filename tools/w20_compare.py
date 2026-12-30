"""Compare an M0 prompt stop with the external oracle.

`screen` checks text-VRAM glyphs against a prompt-wait screenshot.
`ram` lists main-RAM bytes that differ and classifies each one.

`timing_dependent` is used in three cases. The frame span or `--oracle-more`
images disagree with each other at that address. `--agree` names another
oracle image that already holds XNR's byte. Or the address is the high byte
of a big-endian word whose low byte moves in the span. Every other difference
stays `unresolved`. A difference is not dropped because XNR disagrees.
"""

import argparse
import hashlib
import struct
import zlib


PLANE = 0x20000
ANK_BASE = 0x3A800
VISIBLE_COLS = 96
VISIBLE_ROWS = 32


def read_png(path):
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit(f"{path} is not a PNG")
    pos = 8
    width = height = depth = color = None
    idat = bytearray()
    while pos + 8 <= len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        kind = data[pos + 4 : pos + 8]
        chunk = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, color = struct.unpack(">IIBB", chunk[:10])
        elif kind == b"IDAT":
            idat += chunk
        elif kind == b"IEND":
            break
    if depth != 8 or color not in (2, 6):
        raise SystemExit(f"unsupported PNG depth {depth} color {color}")
    channels = 3 if color == 2 else 4
    stride = width * channels
    raw = zlib.decompress(bytes(idat))
    rows = []
    prev = bytearray(stride)
    index = 0
    for _ in range(height):
        filt = raw[index]
        index += 1
        row = bytearray(raw[index : index + stride])
        index += stride
        for x in range(stride):
            left = row[x - channels] if x >= channels else 0
            up = prev[x]
            ul = prev[x - channels] if x >= channels else 0
            if filt == 0:
                pred = 0
            elif filt == 1:
                pred = left
            elif filt == 2:
                pred = up
            elif filt == 3:
                pred = (left + up) // 2
            elif filt == 4:
                pred = paeth(left, up, ul)
            else:
                raise SystemExit(f"PNG filter {filt}")
            row[x] = (row[x] + pred) & 255
        prev = row
        rows.append(row)
    return width, height, channels, rows


def paeth(left, up, upper_left):
    estimate = left + up - upper_left
    choices = (
        (abs(estimate - left), left),
        (abs(estimate - up), up),
        (abs(estimate - upper_left), upper_left),
    )
    return min(choices)[1]


def pixel(rows, channels, x, y):
    row = rows[y]
    i = x * channels
    return (row[i], row[i + 1], row[i + 2])


def cell_bytes(tvram, col, row, plane):
    out = bytearray(16)
    base = plane * PLANE
    for line in range(16):
        out[line] = tvram[base + (row * 16 + line) * 128 + col]
    return bytes(out)


def bold(glyph):
    return bytes((byte | (byte >> 1)) & 0xFF for byte in glyph)


def decode_rows(tvram, cgrom):
    exact = {}
    heavy = {}
    for code in range(256):
        glyph = cgrom[ANK_BASE + code * 16 : ANK_BASE + code * 16 + 16]
        exact.setdefault(glyph, code)
        heavy.setdefault(bold(glyph), code)
    lines = []
    for row in range(VISIBLE_ROWS):
        chars = []
        for col in range(VISIBLE_COLS):
            cell = cell_bytes(tvram, col, row, 0)
            flipped = bytes(byte ^ 0xFF for byte in cell)
            code = exact.get(cell)
            if code is None:
                code = exact.get(flipped)
            if code is None:
                code = heavy.get(cell)
            if code is None or not (0x20 <= code < 0x7F):
                chars.append(" ")
            else:
                chars.append(chr(code))
        lines.append("".join(chars).rstrip())
    return lines


def ink_mask(rows, channels, col, row):
    colors = {}
    for line in range(16):
        for x in range(8):
            color = pixel(rows, channels, col * 8 + x, row * 16 + line)
            colors[color] = colors.get(color, 0) + 1
    background = max(colors, key=colors.get)
    mask = bytearray(16)
    for line in range(16):
        bits = 0
        for x in range(8):
            color = pixel(rows, channels, col * 8 + x, row * 16 + line)
            if color != background:
                bits |= 1 << (7 - x)
        mask[line] = bits
    return bytes(mask)


def screen(args):
    tvram = open(args.tvram, "rb").read()
    if len(tvram) != 0x80000:
        raise SystemExit(f"text VRAM is {len(tvram)} bytes, expected 524288")
    width, height, channels, rows = read_png(args.png)
    print(f"png {width}x{height}")
    if width < VISIBLE_COLS * 8 or height < VISIBLE_ROWS * 16:
        raise SystemExit("screenshot is smaller than the 96x32 text grid")
    direct = inverse = missed = 0
    for row in range(VISIBLE_ROWS):
        for col in range(VISIBLE_COLS):
            mask = ink_mask(rows, channels, col, row)
            plane0 = cell_bytes(tvram, col, row, 0)
            flipped = bytes(byte ^ 0xFF for byte in plane0)
            if mask == plane0:
                direct += 1
            elif mask == flipped:
                inverse += 1
            else:
                missed += 1
                if missed <= 8:
                    print(f"miss {col},{row} png {mask[:4].hex()} plane0 {plane0[:4].hex()}")
    print(f"cells {VISIBLE_COLS * VISIBLE_ROWS} direct {direct} inverse {inverse} missed {missed}")
    cgrom = open(args.cgrom, "rb").read()
    lines = decode_rows(tvram, cgrom)
    print("console:")
    for line in lines:
        print(line)
    if args.baseline:
        import json
        doc = json.load(open(args.baseline, encoding="utf-8"))
        expected = [line.rstrip() for line in doc["baseline"]["console"].split("\n")]
        # The stored console replaces non-ASCII with '?'. Compare the ASCII lines.
        got = [line for line in lines if line.strip()]
        ascii_expected = []
        for line in expected:
            if line and all(ch == "?" or 0x20 <= ord(ch) < 0x7F for ch in line) and "?" not in line:
                ascii_expected.append(line)
        missing = [line for line in ascii_expected if line not in got]
        print(f"ascii console lines {len(ascii_expected)} missing {len(missing)}")
        for line in missing:
            print(f"  missing {line}")


def runs_of(left, right):
    found = []
    index = 0
    limit = min(len(left), len(right))
    while index < limit:
        if left[index] != right[index]:
            start = index
            while index < limit and left[index] != right[index]:
                index += 1
            found.append((start, index))
        else:
            index += 1
    return found


def span_values(path, limit):
    import json
    doc = json.load(open(path, encoding="utf-8"))
    frames = [bytes.fromhex(frame["hex"]) for frame in doc["frames"]]
    values = {}
    width = min(limit, len(frames[0]))
    for address in range(width):
        seen = {frame[address] for frame in frames}
        if len(seen) > 1:
            values[address] = seen
    print(
        f"span frames {len(frames)} ram {doc.get('ram_2mb_sha256', '')} moving {len(values)}"
    )
    return values, [frame[:width] for frame in frames]


def ram(args):
    xnr = open(args.xnr, "rb").read()
    oracle = open(args.oracle, "rb").read()
    extra = [open(path, "rb").read() for path in args.oracle_more]
    agreed = [open(path, "rb").read() for path in args.agree]
    print("xnr", hashlib.sha256(xnr).hexdigest())
    print("oracle", hashlib.sha256(oracle).hexdigest())
    wobble = {}
    frames = []
    for image in extra:
        for index, (first, other) in enumerate(zip(oracle, image)):
            if first != other:
                wobble.setdefault(index, set()).update((first, other))
    if args.span:
        moving, frames = span_values(args.span, len(oracle))
        for address, seen in moving.items():
            wobble.setdefault(address, set()).update(seen)
    print(f"oracle addresses that move across the samples: {len(wobble)}")
    timing = set(wobble)
    for image in agreed:
        for address, (base, other, got) in enumerate(zip(oracle, image, xnr)):
            if other == got and other != base:
                timing.add(address)
    if frames:
        for address in range(0, len(frames[0]) - 1, 2):
            if address + 1 not in wobble:
                continue
            words = {int.from_bytes(frame[address:address + 2], "big") for frame in frames}
            if len(words) > 1:
                timing.add(address)
    ranges = runs_of(oracle, xnr)
    total = sum(end - start for start, end in ranges)
    counts = {"timing_dependent": 0, "unresolved": 0}
    print(f"diff {total} bytes in {len(ranges)} runs")
    for start, end in ranges:
        addr = start
        while addr < end:
            kind = "timing_dependent" if addr in timing else "unresolved"
            piece = addr + 1
            while piece < end and ((piece in timing) == (kind == "timing_dependent")):
                piece += 1
            counts[kind] += piece - addr
            sample_o = oracle[addr:piece].hex()
            sample_x = xnr[addr:piece].hex()
            if piece - addr > 16:
                sample_o = sample_o[:32] + "..."
                sample_x = sample_x[:32] + "..."
            print(f"{addr:06X}-{piece - 1:06X} {piece - addr:4d} {kind} O {sample_o} X {sample_x}")
            addr = piece
    print(
        "timing_dependent {timing_dependent}  unresolved {unresolved}".format(**counts)
    )
    print("this list does not assign abi_or_effect_mismatch; that label is a separate reading of the runs")


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="cmd", required=True)
    screen_cmd = sub.add_parser("screen")
    screen_cmd.add_argument("--tvram", required=True)
    screen_cmd.add_argument("--png", required=True)
    screen_cmd.add_argument("--cgrom", required=True)
    screen_cmd.add_argument("--baseline")
    ram_cmd = sub.add_parser("ram")
    ram_cmd.add_argument("--xnr", required=True)
    ram_cmd.add_argument("--oracle", required=True)
    ram_cmd.add_argument("--oracle-more", nargs="*", default=[])
    ram_cmd.add_argument("--span")
    ram_cmd.add_argument("--agree", nargs="*", default=[])
    args = parser.parse_args()
    if args.cmd == "screen":
        screen(args)
    else:
        ram(args)


if __name__ == "__main__":
    main()
