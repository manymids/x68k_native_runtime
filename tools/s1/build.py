"""Build one guest for each S1 program: tests/guest/s1/s1-NAME.x."""
import os
import subprocess

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
BIN = os.environ.get("M68K_XELF_BIN", r"E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin")
HERE = os.path.join(ROOT, "tests", "guest", "s1")
NAMES = ["attrib", "copyall", "move", "tree", "where", "find", "sort", "more", "fc", "bind"]

if __name__ == "__main__":
    os.environ["PATH"] = BIN + os.pathsep + os.environ["PATH"]
    for number, name in enumerate(NAMES):
        subprocess.run([os.path.join(BIN, "m68k-xelf-gcc.exe"), "-m68000", "-O1", "-Wall", "-Wno-unused-function",
                        f"-DPROGRAM={number}", "-DTABLE=8000", "-Wa,-I../exec", "-o", f"s1-{name}.x", "s1.c",
                        "../exec/execcall.S"], cwd=HERE, check=True)
        os.remove(os.path.join(HERE, f"s1-{name}.x.elf"))
    print("built", len(NAMES))
