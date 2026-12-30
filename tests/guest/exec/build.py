"""Build the EXEC guests. The child has no crt0: its registers are the OS's."""
import os
import subprocess
import sys

BIN = os.environ.get("M68K_XELF_BIN", r"E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin")
HERE = os.path.dirname(os.path.abspath(__file__))
os.environ["PATH"] = BIN + os.pathsep + os.environ["PATH"]
GCC = os.path.join(BIN, "m68k-xelf-gcc.exe")


def gcc(*args):
    subprocess.run([GCC, "-m68000", "-O1", "-Wall", "-Wno-unused-function", *args], cwd=HERE, check=True)


gcc("-nostartfiles", "-nostdlib", "-o", "child.x", "child.S")
for name in sys.argv[1:] or ["exec"]:
    gcc("-o", name + ".x", name + ".c", "execcall.S")
    print("built", name)
