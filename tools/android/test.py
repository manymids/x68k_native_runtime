"""Test the parts of the app that need no Android on this computer.

    python tools/android/test.py [XNR.EXE [GAME_FOLDER]]

With XNR.EXE they also run a program through the pipes: one of the tests, or the
game in GAME_FOLDER, which has game.txt and its disk.
"""
import glob
import os
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
APP = os.path.join(ROOT, "android")


def main():
    with tempfile.TemporaryDirectory() as folder:
        own = [os.path.join(APP, "src", "xnr", "app", name) for name in ("Cores.java", "Disk.java", "Gamepads.java", "Pad.java", "Newest.java", "Record.java", "Runtime.java", "Score.java", "States.java", "Stock.java", "Title.java")]
        tests = glob.glob(os.path.join(APP, "test", "**", "*.java"), recursive=True)
        subprocess.run(["javac", "-encoding", "UTF-8", "--release", "11", "-d", folder, *own, *tests], check=True)
        command = []
        if len(sys.argv) == 2:
            disk = os.path.join(folder, "disk")
            os.mkdir(disk)
            shutil.copy(os.path.join(ROOT, "tests", "guest", "service", "tool.x"), os.path.join(disk, "TOOL.X"))
            # It writes to the screen for ever.
            command = [os.path.abspath(sys.argv[1]), "play", "--sound", "--drive", disk, "TOOL.X", "o"]
        elif len(sys.argv) > 2:
            xnr, game = map(os.path.abspath, sys.argv[1:3])
            with open(os.path.join(game, "game.txt"), encoding="utf-8") as handle:
                *options, program = handle.read().split("\n")[:-1]
            disk = os.path.join(folder, "disk")
            shutil.copytree(os.path.join(game, "disk"), disk)
            command = [xnr, "play", "--sound", *options, "--drive", disk, "--writable", program]
        done = subprocess.run(["java", "-Dfile.encoding=UTF-8", "-cp", folder, "xnr.app.AppTest", *command])
    sys.exit(done.returncode)


if __name__ == "__main__":
    main()
