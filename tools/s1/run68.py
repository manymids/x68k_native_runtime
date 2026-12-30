"""Run the S1 cases on run68x (REUSE-002) and compare with M0.

    python tools/s1/run68.py RUN68.EXE PROGRAMS M0_TABLES

Each program is started on its own, in a folder with the files that s1.c
makes, and its exit code and output are compared with the cases of
M0_TABLES/NAME.bin. run68x is another implementation, not the truth: this
shows where the two differ. COPYALL needs a second drive and MORE needs keys,
which run68x takes from the host; they are left out.
"""
import concurrent.futures
import os
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from build import NAMES, ROOT  # noqa: E402
from show import records  # noqa: E402

LEFT_OUT = ("copyall", "more")
FRUIT = b"pear 3\r\nApple 1\r\nfig 20\r\nbanana\r\npear 1\r\n\r\ncherry pear\r\n"


def text_of(literal):
    """The bytes of a C string, or None for 0."""
    if literal == "0":
        return None
    raw = re.sub(r"\\x(..)", lambda found: chr(int(found[1], 16)), literal[1:-1])
    return re.sub(r"\\(.)", r"\1", raw).encode("latin-1")


def cases():
    with open(os.path.join(ROOT, "tests", "guest", "s1", "s1.c"), encoding="latin-1") as handle:
        source = handle.read()
    string = r'(?:"(?:\\.|[^"\\])*"|0)'
    return [[tuple(map(text_of, pair)) for pair in re.findall(rf"\{{({string}), ({string})\}}", line)]
            for line in re.findall(r"cases\[\] = \{(.*)\};", source)]


def files(folder):
    with open(os.path.join(ROOT, "tests", "guest", "exec", "child.x"), "rb") as handle:
        child = handle.read()
    long_text = b"".join(bytes(ord("a") + (i * 11 + k * 5) % 26 for k in range(3 + i % 7)) + b"\r\n"
                         for i in range(60))
    made = {"A.TXT": FRUIT, "B.TXT": b"pear 3\r\nAPPLE 1\r\nfig 21\r\nbanana\r\nkiwi\r\npear 1\r\n\r\ncherry pear\r\n"
            b"\x8a\xbf\x8e\x9a\r\n", "D1/IN/Z.TXT": b"z\r\n", "D1/X.TXT": b"x in d1\r\npear\r\n", "D1/Y.DAT": b"y",
            "E1.X": child, "E2.X": child, "LONG.TXT": long_text,
            "W.TXT": b"pear  3\r\nApple\t1\r\nfig 20\r\nbanana \r\npear 1\r\n\r\ncherry   pear\r\n", "low.txt": b"low\r\n"}
    os.makedirs(os.path.join(folder, "D1", "IN"))
    os.makedirs(os.path.join(folder, "D2"))
    for name, data in made.items():
        with open(os.path.join(folder, name), "wb") as handle:
            handle.write(data)
        day = (1990, 2, 2) if name in ("B.TXT", "E2.X") else (1990, 1, 1)
        stamp = time.mktime((*day, 12, 0, 0, 0, 0, -1))
        os.utime(os.path.join(folder, name), (stamp, stamp))


def run(run68, programs, tables, number):
    name = NAMES[number]
    wanted = [record for record in records(os.path.join(tables, f"{name}.bin")) if record[0].startswith("case")]
    lines, same = [], 0
    with tempfile.TemporaryDirectory() as folder:
        files(folder)
        for (args, source), (what, state, text) in zip(cases()[number], wanted):
            words = args.decode("cp932").split()
            given = open(os.path.join(folder, source.decode()), "rb") if source else subprocess.DEVNULL
            try:
                # As one line: a list would have its quotes changed.
                line = f'"{run68}" "{os.path.join(programs, name.upper())}.X" {args.decode("cp932")}'
                done = subprocess.run(line, cwd=folder,
                                      stdin=given, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=10)
                found = (f"exit {done.returncode}", done.stdout.decode("cp932", "backslashreplace"))
            except subprocess.TimeoutExpired:
                found = ("no end in 10 s", "")
            if source:
                given.close()
            if found == (state, text):
                same += 1
            elif found[1] == text:
                lines.append(f"  {what} [{' '.join(words)}]: {found[0]}, M0 {state}")
            else:
                lines.append(f"  {what} [{' '.join(words)}]: {found[0]}, M0 {state}; output of {len(found[1])} "
                             f"characters, M0 {len(text)}")
                if os.environ.get("XNR_SHOW"):
                    lines.append(f"    {found[1][:300]!r}\n    {text[:300]!r}")
    return "\n".join([f"{name}: {same} of {len(wanted)} same", *lines])


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    run68, programs, tables = map(os.path.abspath, sys.argv[1:4])
    chosen = [number for number, name in enumerate(NAMES) if name not in LEFT_OUT]
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        for text in pool.map(lambda number: run(run68, programs, tables, number), chosen):
            print(text)


if __name__ == "__main__":
    main()
