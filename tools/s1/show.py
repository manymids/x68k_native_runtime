"""Show the table of an S1 guest, or where two tables differ.

    python tools/s1/show.py TABLE [OTHER]
"""
import struct
import sys


def records(path):
    """Each case as (number, exit code, text), then each file."""
    with open(path, "rb") as handle:
        data = handle.read()
    longs = [value for value, in struct.iter_unpack(">I", data)]
    at = longs.index(0x43415345)
    found = []

    def text():
        nonlocal at
        length = longs[at]
        at += 1
        size = (length + 3) // 4
        raw = b"".join(value.to_bytes(4, "big") for value in longs[at:at + size])[:length]
        at += size
        return raw.decode("cp932", "backslashreplace")  # no two texts become one

    while at < len(longs):
        kind = longs[at]
        at += 1
        if kind == 0x43415345:
            code = struct.unpack(">i", longs[at].to_bytes(4, "big"))[0]
            at += 1
            found.append((f"case {len(found)}", f"exit {code}", text()))
        elif kind == 0x46494C45:
            name = text()
            attributes = longs[at]
            at += 1
            if attributes & 0x10:
                found.append((name, f"{attributes:02x}", "folder"))
            else:
                date, size, total = longs[at:at + 3]
                at += 3
                found.append((name, f"{attributes:02x}", f"date {date:04x} size {size} sum {total:08x}"))
        else:
            raise SystemExit(f"not a table: {kind:08x} at {at - 1}")
    return found


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    first = records(sys.argv[1])
    if len(sys.argv) < 3:
        for name, state, text in first:
            print(f"--- {name}: {state}\n{text}")
        return
    second = records(sys.argv[2])
    different = 0
    for index in range(max(len(first), len(second))):
        left = first[index] if index < len(first) else None
        right = second[index] if index < len(second) else None
        if left != right:
            different += 1
            print(f"<<< {left}\n>>> {right}")
    print(f"{len(first)} and {len(second)} records, {different} differ")


if __name__ == "__main__":
    main()
