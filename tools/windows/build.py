"""Build the window for Windows: target/windows/xnr-window.exe, with xnr.exe beside it.

    python tools/windows/build.py [--test]

It uses the C# compiler that is a part of Windows (.NET Framework 4), so there is
nothing to install. With --test it builds and runs windows/test instead.
Games go to target/windows/games, each in a folder with game.txt and its disk.
"""
import argparse
import glob
import os
import shutil
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
APP = os.path.join(ROOT, "windows")
OUT = os.path.join(ROOT, "target", "windows")
CSC = os.path.expandvars(r"%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe")


def compile_to(out, kind, sources, *more):
    subprocess.run([CSC, "/nologo", "/codepage:65001", "/warn:4", "/warnaserror", "/optimize", "/platform:x64", f"/target:{kind}",
                    f"/out:{out}", "/r:System.Windows.Forms.dll", "/r:System.Drawing.dll", *more, *sources], check=True)


def build(out, env):
    """xnr.exe and the window, in the folder `out`."""
    os.makedirs(out, exist_ok=True)
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "xnr-cli"], cwd=ROOT, env=env, check=True)
    built = env.get("CARGO_TARGET_DIR", os.path.join(ROOT, "target"))
    shutil.copy(os.path.join(built, "release", "xnr.exe"), out)
    program = os.path.join(out, "xnr-window.exe")
    compile_to(program, "winexe", glob.glob(os.path.join(APP, "src", "*.cs")), "/win32manifest:" + os.path.join(APP, "app.manifest"))
    return program


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--test", action="store_true")
    test = parser.parse_args().test
    if test:
        os.makedirs(OUT, exist_ok=True)
        sources = glob.glob(os.path.join(APP, "src", "*.cs"))
        program = os.path.join(OUT, "window-test.exe")
        tests = glob.glob(os.path.join(APP, "test", "*.cs"))
        compile_to(program, "exe", [*sources, *tests], "/main:XnrWindow.WindowTest")
        return subprocess.run([program]).returncode
    print(build(OUT, os.environ))
    return 0


if __name__ == "__main__":
    sys.exit(main())
