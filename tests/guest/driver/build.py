"""Build the drivers and the guests that look at them (reports/p6-drivers.md)."""
import os
import subprocess
import sys

BIN = os.environ.get("M68K_XELF_BIN", r"E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin")
HERE = os.path.dirname(os.path.abspath(__file__))
os.environ["PATH"] = BIN + os.pathsep + os.environ["PATH"]
GCC = os.path.join(BIN, "m68k-xelf-gcc.exe")
DRIVERS = {
    "chr": ["-DBLOCK=0", "-DATTRIBUTES=0xC000"],
    "blk": ["-DBLOCK=1"],
    "twin": ["-DBLOCK=1", "-DUNITS=2", '-DNAME="XNRTWIN"'],
    "two": ["-DBLOCK=0", "-DATTRIBUTES=0x8000", '-DNAME="XNRTWO1 "', '-DSECOND="XNRTWO2 "'],
    "bad": ["-DBLOCK=0", "-DATTRIBUTES=0x8000", '-DNAME="XNRBAD  "', "-DINITS=0x700D"],
    "gone": ["-DBLOCK=0", "-DATTRIBUTES=0x8000", '-DNAME="XNRGONE "', "-DLEAVES"],
    # Always another disk, and some ten million instructions for each sector.
    "slow": ["-DBLOCK=1", "-DSLOW=5000000"],
    # Always another disk, with a sector that cannot be read.
    "torn": ["-DBLOCK=1", "-DSLOW=1", "-DTORN"],
    "nest": ["-DBLOCK=0", "-DATTRIBUTES=0x8000", '-DNAME="XNRNEST "', "-DNESTS"],
    "auxd": ["-DBLOCK=0", "-DATTRIBUTES=0x8000", '-DNAME="AUX     "'],
}

PARTS = {"char": 9, "block": 3}


def gcc(*args):
    subprocess.run([GCC, "-m68000", *args], cwd=HERE, check=True)


for name in sys.argv[1:] or [*DRIVERS, "char", "block", "chain", "ram"]:
    if name in DRIVERS:
        gcc("-nostartfiles", "-nostdlib", *DRIVERS[name], "-o", name + ".sys", "logger.S")
    else:
        for part in range(1, PARTS.get(name, 1) + 1):
            gcc("-O1", "-std=gnu99", "-Wall", "-Wno-unused", f"-DPART={part}", "-I../exec", "-Wa,-I../exec",
                "-o", f"{name}{part}.x", name + ".c", "../exec/execcall.S")
    print("built", name)
