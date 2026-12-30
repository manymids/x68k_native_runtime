"""Build the guests of the W3.1 to W3.3 and W4.1 reviews (written by their reviewer).

waitirq.S makes two programs: in `waitnested` the key interrupt waits too.
"""
import os
import struct
import subprocess
import tempfile

BIN = os.environ.get("M68K_XELF_BIN", r"E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin")
HERE = os.path.dirname(os.path.abspath(__file__))


def tool(name, *args):
    subprocess.run([os.path.join(BIN, f"m68k-xelf-{name}.exe"), *args], cwd=HERE, check=True)


with tempfile.TemporaryDirectory() as work:
    for name, source, more in (("edges", "edges", []), ("motion", "motion", []), ("waitirq", "waitirq", []),
                               ("waitnested", "waitirq", ["--defsym", "NESTED=1"])):
        part = lambda suffix: os.path.join(work, name + suffix)
        tool("as", "-m68000", *more, "-o", part(".o"), source + ".S")
        tool("ld", "-Ttext=0", "-e", "_start", "-o", part(".elf"), part(".o"))
        tool("objcopy", "-O", "binary", "-j", ".text", part(".elf"), part(".raw"))
        with open(part(".raw"), "rb") as handle:
            code = handle.read()
        header = bytearray(64)
        header[:2] = b"HU"
        struct.pack_into(">I", header, 12, len(code))
        with open(os.path.join(HERE, name + ".x"), "wb") as handle:
            handle.write(header + code)
        print(name, len(code))

# vfs.c is the W4.1 reviewer's file guest, in C. m68k-xelf-gcc links it.
subprocess.run([os.path.join(BIN, "m68k-xelf-gcc.exe"), "-m68000", "-O1", "-o", "vfs.x", "vfs.c"], cwd=HERE,
               check=True)
print("vfs")
