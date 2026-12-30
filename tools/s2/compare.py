"""Compare the snapshots of one S2 program from the oracle and from XNR.

    python tools/s2/compare.py ORACLE_DIR XNR_DIR NAME... [--m3]

Some bytes of the IOCS work follow how long the machine has run, which the
two do not share to the cycle: the timers' counts, the blink of the text
cursor, the stage of asking the mouse, the call that is running, and the speed
the ROM measures at start. They are left out, and so is the text cursor cell
when only one side has it drawn. Everything else counts.

M3 has no ROM, and keeps in the work of IOCS only what programs were seen to
use. With --m3 the work is not compared, and the places on the screen that
differ are listed.
"""
import sys

REGIONS = ["work", "text", "graphic", "video", "sprite", "pcg"]
# Offsets in the work region, which starts at $800.
TIMING = {0x933, 0x991, 0xA0E, 0xA0F, 0xCB8, 0xCB9} | set(range(0x9B2, 0x9DA))


def cursor_cell(work):
    """Text VRAM offsets of the cursor cell on planes 0 and 1."""
    word = lambda at: int.from_bytes(work[at - 0x800:at - 0x800 + 2], "big")
    long = lambda at: int.from_bytes(work[at - 0x800:at - 0x800 + 4], "big")
    column = min(word(0x974), word(0x970))
    start = long(0x948) + word(0x976) * 16 * 128 + column
    return {plane * 0x20000 + (start + line * 128) % 0x20000 for plane in (0, 1) for line in range(16)}


def main():
    m3 = "--m3" in sys.argv
    oracle, xnr, *names = [word for word in sys.argv[1:] if word != "--m3"]
    clean = True
    for name in names:
        parts = {}
        for region in REGIONS:
            with open(f"{oracle}/{name}-{region}.bin", "rb") as handle:
                left = handle.read()
            with open(f"{xnr}/{name}-{region}.bin", "rb") as handle:
                right = handle.read()
            parts[region] = (left, right)
        skip = {"work": {at - 0x800 for at in TIMING}, "text": set()}
        skip["text"] = cursor_cell(parts["work"][0]) | cursor_cell(parts["work"][1])
        row = []
        cells = set()
        for region, (left, right) in parts.items():
            if m3 and region == "work":
                continue
            ignored = skip.get(region, set())
            differ = [at for at in range(len(left)) if left[at] != right[at] and at not in ignored]
            clean &= not differ
            if m3 and region == "text":
                cells |= {f"row {at % 0x20000 // 2048} column {at % 128}" for at in differ}
            if m3 and region == "graphic":
                cells |= {f"dots x {at % 1024 // 16 * 8} y {at // 1024 // 8 * 8}" for at in differ}
            row.append(f"{region} {len(differ)}")
        print(f"{name}: " + ", ".join(row))
        for cell in sorted(cells):
            print("   ", cell)
    sys.exit(0 if clean else 1)


if __name__ == "__main__":
    main()
