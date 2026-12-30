"""Build the loader guest. Its child is raw code: no header, no base."""
import os
import subprocess

BIN = os.environ.get("M68K_XELF_BIN", r"E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin")
HERE = os.path.dirname(os.path.abspath(__file__))
os.environ["PATH"] = BIN + os.pathsep + os.environ["PATH"]


def tool(name, *args):
    subprocess.run([os.path.join(BIN, f"m68k-xelf-{name}.exe"), *args], cwd=HERE, check=True)


tool("as", "-m68000", "-o", "raw.o", "raw.S")
tool("objcopy", "-O", "binary", "-j", ".text", "raw.o", "child.x")
os.remove(os.path.join(HERE, "raw.o"))
tool("gcc", "-m68000", "-O1", "-Wall", "-Wno-unused-function", "-o", "load.x", "load.c", "../exec/execcall.S")
print("built load")
