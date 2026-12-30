"""Look for bytes of the ROMs and of Human68k in a built program (LIC-004).

    python tools/rom_overlap.py target/release/xnr.exe [--least 12]

It lists every longest run of at least that many bytes that the program shares
with one of the local reference files, at every place of both: each piece of
the program is compared with each place of the reference that starts the same.
A run counts when some piece of it as long as the limit has five or more
different bytes; runs of a few values say nothing. Nothing of the files is
printed but text.
"""
import argparse
import os
from collections import defaultdict

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REFERENCES = ["keropi/IPLROMXV.DAT", "keropi/cgrom.dat", "HUMAN302.XDF"]


def runs(program, reference, least):
    """(program place, reference place, length) of each longest common run."""
    places = defaultdict(list)
    for at in range(len(reference) - least + 1):
        piece = reference[at:at + least]
        if len(set(piece)) >= 5:
            places[piece].append(at)
    found = set()
    for at in range(len(program) - least + 1):
        for other in places.get(program[at:at + least], ()):
            back = 0
            while back < min(at, other) and program[at - back - 1] == reference[other - back - 1]:
                back += 1
            length = least + back
            start, start_other = at - back, other - back
            while (start + length < len(program) and start_other + length < len(reference)
                   and program[start + length] == reference[start_other + length]):
                length += 1
            found.add((start, start_other, length))
    return sorted(found)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("program")
    parser.add_argument("--least", type=int, default=12)
    args = parser.parse_args()
    with open(args.program, "rb") as handle:
        program = handle.read()
    total = 0
    for name in REFERENCES:
        path = os.path.join(ROOT, name)
        if not os.path.exists(path):
            print(f"{name}: not here")
            continue
        with open(path, "rb") as handle:
            reference = handle.read()
        for at, found, length in runs(program, reference, args.least):
            data = program[at:at + length]
            text = data.decode("ascii") if all(32 <= byte < 127 for byte in data) else ""
            print(f"{name} +{found:06X} {length} bytes at {at:08X} {text!r}")
            total += 1
    print(f"{total} runs")


if __name__ == "__main__":
    main()
