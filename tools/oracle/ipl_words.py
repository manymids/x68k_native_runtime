"""Print a few IPL instruction words. The image stays on disk."""

from pathlib import Path

image = Path("keropi/IPLROMXV.DAT").read_bytes()


def words(guest: int, count: int) -> str:
    off = guest - 0xFE0000
    blob = image[off : off + count * 2]
    return " ".join(f"{int.from_bytes(blob[i : i + 2], 'big'):04X}" for i in range(0, len(blob), 2))


print("call", words(0xFF0D20, 12))
print("iocs", words(0xFF1E10, 16))
