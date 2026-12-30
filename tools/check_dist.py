"""Verify distribution hygiene: no proprietary ROMs/OS/disk images tracked in git,
and required license/notice files are present.

    python tools/check_dist.py
"""
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

REQUIRED_FILES = [
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "third_party/manifest.toml",
    "third_party/rust-licenses.txt",
]

FORBIDDEN_PREFIXES = (
    "keropi/",
    "local-roms/",
    ".oracle/",
)

FORBIDDEN_EXTENSIONS = (
    ".xdf",
    ".2hd",
    ".hdf",
    ".hds",
    ".hdm",
    ".dim",
    ".d88",
    ".dat",
)

# Legitimate in-repo data files that happen to end with .dat (if any) would go here.
ALLOWED_DAT = set()


def main() -> int:
    errors = []

    for rel in REQUIRED_FILES:
        path = os.path.join(ROOT, rel)
        if not os.path.isfile(path) or os.path.getsize(path) == 0:
            errors.append(f"missing or empty required file: {rel}")

    tracked = subprocess.check_output(
        ["git", "ls-files"], cwd=ROOT, text=True
    ).splitlines()

    for rel in tracked:
        low = rel.lower()
        if any(low.startswith(prefix) for prefix in FORBIDDEN_PREFIXES):
            errors.append(f"forbidden directory tracked in git: {rel}")
        ext = os.path.splitext(low)[1]
        if ext in FORBIDDEN_EXTENSIONS and low not in ALLOWED_DAT:
            errors.append(f"forbidden ROM/disk image tracked in git: {rel}")

    if errors:
        for err in errors:
            print(f"dist-check FAILED: {err}", file=sys.stderr)
        return 1

    print(f"dist-check: {len(tracked)} tracked files clean, required notices present")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
