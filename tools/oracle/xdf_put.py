"""Add files to the root directory of a FAT12 XDF image (Human68k 2HD).

Usage: python xdf_put.py <image.xdf> <file> [<file> ...]

Writes in place, so run it on a copy. Timestamps are fixed
(2026-01-01 00:00:00) to keep the image hash reproducible.
"""
import os
import struct
import sys

FIXED_TIME = 0
FIXED_DATE = ((2026 - 1980) << 9) | (1 << 5) | 1


def short_name(path):
    base = os.path.basename(path).upper()
    stem, _, ext = base.partition(".")
    if not (1 <= len(stem) <= 8 and len(ext) <= 3):
        raise ValueError(f"not an 8.3 name: {base}")
    return stem.ljust(8).encode("ascii") + ext.ljust(3).encode("ascii")


class Fat12Image:
    def __init__(self, data):
        self.d = bytearray(data)
        (self.bps, self.spc, self.reserved, self.nfats, self.root_entries,
         self.total, _media, self.spf) = struct.unpack_from("<HBHBHHBH", self.d, 0x0B)
        self.fat_off = self.reserved * self.bps
        self.root_off = (self.reserved + self.nfats * self.spf) * self.bps
        root_bytes = self.root_entries * 32
        self.data_off = self.root_off + root_bytes
        self.cluster_bytes = self.bps * self.spc
        self.nclusters = (self.total * self.bps - self.data_off) // self.cluster_bytes

    def fat_get(self, n):
        off = self.fat_off + n * 3 // 2
        v = self.d[off] | (self.d[off + 1] << 8)
        return (v >> 4) if n & 1 else (v & 0xFFF)

    def fat_set(self, n, val):
        for i in range(self.nfats):
            off = self.fat_off + i * self.spf * self.bps + n * 3 // 2
            v = self.d[off] | (self.d[off + 1] << 8)
            v = ((v & 0x000F) | (val << 4)) if n & 1 else ((v & 0xF000) | val)
            self.d[off] = v & 0xFF
            self.d[off + 1] = v >> 8

    def put(self, name83, payload):
        slot = None
        for k in range(self.root_entries):
            off = self.root_off + k * 32
            first = self.d[off]
            if self.d[off:off + 11] == name83 and first not in (0x00, 0xE5):
                raise ValueError(f"{name83!r} already exists")
            if slot is None and first in (0x00, 0xE5):
                slot = off
        if slot is None:
            raise RuntimeError("root directory full")

        need = max(1, -(-len(payload) // self.cluster_bytes)) if payload else 0
        chain = [c for c in range(2, self.nclusters + 2) if self.fat_get(c) == 0][:need]
        if len(chain) < need:
            raise RuntimeError("disk full")
        for i, c in enumerate(chain):
            self.fat_set(c, chain[i + 1] if i + 1 < len(chain) else 0xFFF)
            start = self.data_off + (c - 2) * self.cluster_bytes
            piece = payload[i * self.cluster_bytes:(i + 1) * self.cluster_bytes]
            self.d[start:start + self.cluster_bytes] = piece.ljust(self.cluster_bytes, b"\0")

        entry = bytearray(32)
        entry[0:11] = name83
        entry[11] = 0x20
        struct.pack_into("<HHHI", entry, 22, FIXED_TIME, FIXED_DATE,
                         chain[0] if chain else 0, len(payload))
        self.d[slot:slot + 32] = entry


def main(argv):
    if len(argv) < 3:
        print(__doc__)
        return 2
    image = argv[1]
    with open(image, "rb") as f:
        img = Fat12Image(f.read())
    for path in argv[2:]:
        with open(path, "rb") as f:
            img.put(short_name(path), f.read())
        print(f"added {os.path.basename(path)}")
    with open(image, "wb") as f:
        f.write(img.d)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
