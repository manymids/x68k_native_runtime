"""Keep or check what the S1 programs did on M0, as hashes.

    python tools/s1/expect.py keep FOLDER     write tests/guest/s1/expected.json
    python tools/s1/expect.py check FOLDER    compare FOLDER/NAME.bin with it

What the programs print is theirs, so only hashes of it are in the repository.
"""
import hashlib
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from build import NAMES, ROOT  # noqa: E402
from show import records  # noqa: E402

EXPECTED = os.path.join(ROOT, "tests", "guest", "s1", "expected.json")


def read(folder):
    return {name: [[what, state, hashlib.sha256(text.encode("utf-8")).hexdigest()[:16]]
                   for what, state, text in records(os.path.join(folder, f"{name}.bin"))] for name in NAMES}


def main():
    found = read(sys.argv[2])
    if sys.argv[1] == "keep":
        with open(EXPECTED, "w", encoding="utf-8", newline="\n") as handle:
            json.dump(found, handle, indent=0, ensure_ascii=False)
            handle.write("\n")
        print("kept", sum(map(len, found.values())), "records")
        return
    with open(EXPECTED, encoding="utf-8") as handle:
        wanted = json.load(handle)
    bad = 0
    for name in NAMES:
        wrong = [left[0] for left, right in zip(wanted[name], found[name]) if left != right]
        if len(wanted[name]) != len(found[name]):
            wrong.append(f"{len(found[name])} records for {len(wanted[name])}")
        bad += bool(wrong)
        print(f"{name}: {'same' if not wrong else 'differs: ' + ', '.join(wrong)}")
    sys.exit(bad != 0)


if __name__ == "__main__":
    main()
