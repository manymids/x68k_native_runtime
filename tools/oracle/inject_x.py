"""Place one Human68k .X into a copy of a 2HD image.

The image is the P0 baseline shape: 1024-byte sectors, one FAT12 at sector 1
(4 sectors), 192 root entries at sector 5, data starting at sector 11, one
sector per cluster. The source image is not modified.
"""
import argparse
import shutil


SECTOR = 1024
FAT_OFF = SECTOR
FAT_SECS = 4
ROOT_OFF = 5 * SECTOR
ROOT_ENTRIES = 192
DATA_SECTOR = 11


def fat_get(fat, index):
    offset = (index * 3) // 2
    word = fat[offset] | (fat[offset + 1] << 8)
    if index & 1:
        return (word >> 4) & 0xFFF
    return word & 0xFFF


def fat_set(fat, index, value):
    offset = (index * 3) // 2
    word = fat[offset] | (fat[offset + 1] << 8)
    if index & 1:
        word = (word & 0x000F) | ((value & 0xFFF) << 4)
    else:
        word = (word & 0xF000) | (value & 0xFFF)
    fat[offset] = word & 0xFF
    fat[offset + 1] = (word >> 8) & 0xFF


def first_free_cluster(fat):
    for index in range(2, 0xFF0):
        if fat_get(fat, index) == 0:
            return index
    raise SystemExit("no free cluster")


def first_free_dir(image):
    for index in range(ROOT_ENTRIES):
        at = ROOT_OFF + index * 32
        if image[at] in (0x00, 0xE5):
            return index
    raise SystemExit("root directory is full")


def inject(image, payload, name):
    if len(name) != 11:
        raise SystemExit("name must be 8.3 without the dot, 11 bytes")
    fat = bytearray(image[FAT_OFF:FAT_OFF + FAT_SECS * SECTOR])
    clusters = []
    remaining = payload
    while remaining:
        cluster = first_free_cluster(fat)
        chunk = remaining[:SECTOR]
        remaining = remaining[SECTOR:]
        fat_set(fat, cluster, 0xFFF)
        clusters.append((cluster, chunk))
        # Keep the allocated cluster marked so the next search skips it.
        # 0xFFF is the end mark; a chain is written below.
    for i, (cluster, _) in enumerate(clusters):
        nxt = 0xFFF if i + 1 == len(clusters) else clusters[i + 1][0]
        fat_set(fat, cluster, nxt)
    image[FAT_OFF:FAT_OFF + len(fat)] = fat
    for cluster, chunk in clusters:
        sector = DATA_SECTOR + (cluster - 2)
        at = sector * SECTOR
        image[at:at + SECTOR] = chunk.ljust(SECTOR, b"\x00")
    slot = first_free_dir(image)
    entry = bytearray(32)
    entry[0:11] = name.encode("ascii")
    entry[11] = 0x20
    entry[26:28] = clusters[0][0].to_bytes(2, "little")
    entry[28:32] = len(payload).to_bytes(4, "little")
    at = ROOT_OFF + slot * 32
    image[at:at + 32] = entry
    return clusters[0][0]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--disk", required=True)
    parser.add_argument("--x", required=True)
    parser.add_argument("--name", required=True, help="8.3 without a dot, 11 characters")
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    shutil.copyfile(args.disk, args.out)
    payload = open(args.x, "rb").read()
    image = bytearray(open(args.out, "rb").read())
    cluster = inject(image, payload, args.name)
    open(args.out, "wb").write(image)
    print(f"cluster {cluster} bytes {len(payload)}")


if __name__ == "__main__":
    main()
