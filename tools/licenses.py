"""Collect the license texts of the Rust crates in Cargo.lock.

    python tools/licenses.py            write third_party/rust-licenses.txt
    python tools/licenses.py --check    fail when that file is out of date

The text of every crate is here, also of those that only run while building.
Where a crate offers a choice, XNR takes the MIT license.
"""
import json
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "third_party", "rust-licenses.txt")
RULE = "=" * 78


def texts(folder):
    """The names of the files to show: the MIT license, and what comes with it."""
    names = sorted(os.listdir(folder))
    mit = [name for name in names if name.lower() == "license-mit"] or [name for name in names if name == "LICENSE"]
    return mit[:1], [name for name in names if name == "LICENSE-UNICODE"]


def collect():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1"], cwd=ROOT))
    parts = [__doc__.split("\n\n")[2].strip() + "\n\nMade by tools/licenses.py from Cargo.lock.\n"]
    for package in sorted(metadata["packages"], key=lambda package: (package["name"], package["version"])):
        # Crates of the workspace have no source. The copy of m68k-rs under
        # third_party/ is a crate from outside too, and its license goes in.
        kept = os.path.join(ROOT, "third_party") + os.sep
        if package["source"] is None and not package["manifest_path"].startswith(kept):
            continue
        folder = os.path.dirname(package["manifest_path"])
        mit, more = texts(folder)
        if not mit or "MIT" not in (package["license"] or ""):
            sys.exit(f"licenses: {package['name']} has no MIT license: look at it by hand")
        parts.append(f"{RULE}\n{package['name']} {package['version']}: {package['license']}\n{package['repository']}\n{RULE}\n")
        for name in mit + more:
            with open(os.path.join(folder, name), encoding="utf-8") as handle:
                parts.append("\n".join(line.rstrip() for line in handle.read().strip().splitlines()) + "\n")
    return "\n".join(parts)


def main():
    wanted = collect()
    if "--check" in sys.argv[1:]:
        try:
            with open(OUT, encoding="utf-8") as handle:
                same = handle.read() == wanted
        except FileNotFoundError:
            same = False
        if not same:
            sys.exit("licenses: third_party/rust-licenses.txt is out of date; run python tools/licenses.py")
        print("licenses: third_party/rust-licenses.txt fits Cargo.lock")
        return
    with open(OUT, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(wanted)


if __name__ == "__main__":
    main()
