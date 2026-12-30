"""Run HELLO.X three times on M0 and record the output file, exit, and TVRAM.

Each run is a fresh boot of a fresh disk copy. The command is `hello > out.txt`.
The shell does not print the exit code. The program asks for 0.
"""
import hashlib
import json
import os
import shutil
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from inject_x import (  # noqa: E402
    DATA_SECTOR,
    FAT_OFF,
    FAT_SECS,
    ROOT_ENTRIES,
    ROOT_OFF,
    SECTOR,
    fat_get,
)
from mcp_stdio import Mcp  # noqa: E402
from regbase import PROMPT, RTC_EPOCH, ROOT  # noqa: E402

EXE = os.path.join(ROOT, ".oracle", "arcl-build-nomcry", "arcl_windows_x68k.exe")
IPL = os.path.join(ROOT, "keropi", "IPLROMXV.DAT")
CG = os.path.join(ROOT, "keropi", "cgrom.dat")
DISK = os.path.join(ROOT, "HUMAN302.XDF")
PROBE = os.path.join(ROOT, "tests", "guest", "hello", "hello.x")
TVRAM = 0xE00000
TVRAM_BYTES = 0x20000


def read_root(image, name):
    fat = image[FAT_OFF:FAT_OFF + FAT_SECS * SECTOR]
    raw = name.encode("ascii")
    for index in range(ROOT_ENTRIES):
        at = ROOT_OFF + index * 32
        if image[at:at + 11].lower() != raw.lower():
            continue
        cluster = int.from_bytes(image[at + 26:at + 28], "little")
        size = int.from_bytes(image[at + 28:at + 32], "little")
        data = bytearray()
        while 2 <= cluster < 0xFF0 and len(data) < size + SECTOR:
            sector = DATA_SECTOR + (cluster - 2)
            data += image[sector * SECTOR:(sector + 1) * SECTOR]
            cluster = fat_get(fat, cluster)
        return bytes(data[:size])
    return None


def tvram_sha256(mcp):
    blob = bytearray()
    addr = TVRAM
    left = TVRAM_BYTES
    while left:
        step = min(left, 65536)
        payload, err = mcp.tool(
            "arcl_read_mem", {"address": f"0x{addr:X}", "length": step}
        )
        if err or not isinstance(payload, dict) or "data" not in payload:
            return None, err or payload
        blob += bytes.fromhex(payload["data"])
        addr += step
        left -= step
    return hashlib.sha256(blob).hexdigest(), None


def one_run(index):
    parent = os.environ.get("TMP") or os.environ.get("TEMP")
    work = tempfile.mkdtemp(prefix=f"xnrhello{index}_", dir=parent)
    keropi = os.path.join(work, "sys", "keropi")
    os.makedirs(keropi)
    shutil.copyfile(IPL, os.path.join(keropi, "iplrom.dat"))
    shutil.copyfile(CG, os.path.join(keropi, "cgrom.dat"))
    image = bytearray(open(DISK, "rb").read())
    from inject_x import inject

    inject(image, open(PROBE, "rb").read(), "HELLO   X  ")
    disk = os.path.join(work, "HUMAN302.XDF")
    open(disk, "wb").write(image)
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    cmd = [
        EXE,
        "--mcp",
        "--no-window",
        "--mcp-layers",
        "all",
        "--system-dir",
        os.path.join(work, "sys"),
        disk,
    ]
    mcp = Mcp(cmd, cwd=work)
    row = {"index": index}
    try:
        mcp.initialize()
        boot, err = mcp.tool("arcl_run", {"frames": 3000, "text_match": PROMPT})
        row["boot_error"] = err
        row["boot_frame"] = boot.get("frame") if isinstance(boot, dict) else None
        ran, err = mcp.tool("arcl_command", {"command": "hello > out.txt"})
        row["run_error"] = err
        row["prompt"] = ran.get("prompt") if isinstance(ran, dict) else None
        text = (ran.get("console") if isinstance(ran, dict) else "") or ""
        start = text.rfind("A>hello")
        row["tail"] = text[start:] if start >= 0 else text[-400:]
        digest, terr = tvram_sha256(mcp)
        row["tvram_sha256"] = digest
        row["tvram_error"] = terr
    finally:
        mcp.close()
    written = bytearray(open(disk, "rb").read())
    body = read_root(written, "OUT     TXT")
    row["out_txt"] = None if body is None else body.decode("latin1")
    row["out_sha256"] = None if body is None else hashlib.sha256(body).hexdigest()
    return row


def main():
    rows = [one_run(i) for i in (1, 2, 3)]
    dest = os.path.join(ROOT, "reports", "raw", "hello-m0.json")
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    with open(dest, "w", encoding="utf-8") as f:
        json.dump(rows, f, ensure_ascii=False, indent=2)
    for row in rows:
        print(row["index"], row.get("prompt"), row.get("out_txt"), row.get("tvram_sha256"), row.get("tvram_error"))
        print(row.get("tail"))


if __name__ == "__main__":
    main()
