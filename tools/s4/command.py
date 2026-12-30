"""Type the same lines to COMMAND.X on the oracle and in M3 and compare the
screen after each line, then the files on the disk.

    python tools/s4/command.py XNR OUT [GROUP]...

Both have the same disk, made from the user's HUMAN302.XDF, which is only read:
no resident program and no driver is started. A line of the script is what is
typed; what is behind a tab in it is typed while the program waits: <c> is
CTRL+C, <f3> a key. "cursor" means that only the blinking cursor differs: one
cell that is full on one side and empty on the other. The digits of a time
differ too.
"""
import concurrent.futures
import os
import re
import shutil
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
for part in ("tools/oracle", "tests/s2", "tools/s2"):
    sys.path.insert(0, os.path.join(ROOT, *part.split("/")))
import make_scripts  # noqa: E402
from m3 import unpack  # noqa: E402
from make_disks import inject  # noqa: E402
from text_vram import disk_image  # noqa: E402

PLAIN = {"-": ("minus", 0x0C), "^": ("equals", 0x0D), "/": ("slash", 0x33), ";": ("semicolon", 0x27),
         ":": ("quote", 0x28), "\\": ("backslash", 0x0E)}
SHIFTED = {">": ".", "<": ",", "|": "\\", "=": "-", "+": ";", "*": ":", "?": "/", "%": "5", '"': "2", "$": "4",
           "!": "1", "&": "6", "'": "7", "(": "8", ")": "9"}
NAMED = {"back": ("backspace", 0x0F), "escape": ("escape", 0x01), "tab": ("tab", 0x10), "up": ("up", 0x3C),
         "left": ("left", 0x3B), "insert": ("insert", 0x5E), "f4": ("f4", 0x66), "f5": ("f5", 0x67), "f1": ("f1", 0x63), "f2": ("f2", 0x64), "f3": ("f3", 0x65)}
FILES = {
    "ONE     TXT": b"line one\r\nline two\r\nline three\r\n\x1a",
    "TWO     TXT": b"zebra\r\napple\r\nmango\r\n",
    "ARGS    BAT": b"echo off\r\necho first %1 second %2 all %0\r\nshift\r\necho now %1\r\n",
    "FLOW    BAT": (b"echo off\r\nif exist one.txt echo there\r\nif not exist no.txt echo not there\r\n"
                    b"if %1 == yes goto yes\r\necho no\r\ngoto end\r\n:yes\r\necho yes\r\n:end\r\n"
                    b"for %%f in (one.txt two.txt) do echo for %%f\r\nrem nothing\r\necho done\r\n"),
    "LOUD    BAT": b"echo loud\r\nver\r\npause\r\necho after\r\n",
    "OUTER   BAT": b"echo off\r\necho outer\r\nargs.bat a b\r\necho back in outer\r\n",
    "CODE    BAT": b"echo off\r\nfind \"no such\" one.txt\r\nif errorlevel 1 echo one\r\nif errorlevel 2 echo two\r\n",
}
# Frames after a line. The disk of the oracle needs its time.
PAUSE = {"files": 300, "copies": 300, "folders": 300, "pipes": 500, "more": 500}
GROUPS = {
    "files": [
        "dir", "dir /w", "dir *.txt", "dir one.*", "dir nothing.txt", "dir bin\\s*.x", "copy one.txt new.txt", "type new.txt",
        "copy one.txt+two.txt both.txt", "type both.txt", "copy one.txt one.txt", "copy nothing.txt x.txt",
        "ren new.txt old.txt", "ren old.txt two.txt", "dir *.txt"],
    "folders": [
        "md sub", "md sub", "copy *.txt sub", "cd sub", "cd",
        "dir", "del one.txt", "del nothing.txt", "del *.*", "\ty", "\tn", "cd \\", "rd sub", "del sub\\*.txt", "\ty", "rd sub"],
    "copies": [
        "copy one.txt con", "copy one.txt nul", "copy con typed.txt", "\thello there", "\t<z>", "type typed.txt", "del typed.txt", "type nothing.txt", "dir"],
    "batch": [
        "args one two three", "args", "flow yes", "flow no", "loud", "\t ", "outer", "code", "echo off", "echo on",
        "for %f in (one.txt two.txt) do type %f", "if exist one.txt echo yes", "if not exist one.txt echo yes",
        "rem what", "pause", "\t ", "nothing.bat", "echo", "goto x", "shift"],
    "pipes": [
        "echo first > a.txt", "echo second >> a.txt", "type a.txt", "sort < two.txt", "sort < two.txt > sorted.txt",
        "type sorted.txt", "type two.txt | sort", "type one.txt | find \"two\"", "dir *.txt | sort > list.txt", "dir *.*"],
    "more": [
        "type two.txt | sort | more", "echo lost > nul", "type < one.txt", "echo a > no\\such.txt", "sort < nothing.txt",
        "ver > ver.txt", "type ver.txt", "command /c echo inner > c.txt", "type c.txt", "del *.txt", "dir"],
    "settings": [
        "ver", "vol", "date", "\t", "time", "\t", "date 99-13-45", "\t", "path", "path a:\\;a:\\bin", "path", "set",
        "set name=value", "set name", "set", "echo %name%", "set name=", "prompt $p$g", "prompt", "verify", "verify on",
        "verify", "verify off", "break", "break on", "break", "break off"],
    "errors": [
        "nothing", "dir z:", "z:", "a:", "command", "echo in the child", "exit", "command /c ver", "cd nowhere", "screen", "tree bin",
        "hello world", "dir /q", "copy", "ren a", "del", "type", "md", "rd", "a:one.txt", "\\bin\\tree.x \\sys"],
    "breaks": [
        "echo abc", "\tdir<c>", "loud", "\t<c>", "\ty", "loud", "\t<c>", "\tn", "pause", "\t<c>", "copy con x.txt",
        "\tabc", "\t<c>", "dir x.txt", "del *.txt", "\t<c>", "sort", "\tb", "\ta", "\t<c>", "dir | more", "\t<c>", "ver",
        "date", "\t<c>", "ver"],
    "edit": [
        "echo abcdef", "\t<f3>", "\t<f1><f1><f1><f3>", "\tx<f2>d<f3>", "\t<f4>o<f3>", "\t<insert>x<f3>", "\t<f5>ver", "echo abx<back>c", "echo abc<left><left>z", "abc<escape>ver",
        "\t<up>", "ty<tab>", "\t<f1><f2>f"],
}


def typed(text):
    lines = []
    for char in text:
        shift = char in SHIFTED
        char = SHIFTED.get(char, char)
        if shift:
            lines += ["press shift 70", "run 4"]
        lines += make_scripts.tap(*PLAIN.get(char) or make_scripts.KEYS[char], 6)
        if shift:
            lines += ["release shift 70", "run 4"]
    return lines


def script(lines, first, pause):
    steps = [f"run {first}"] + typed("path a:\\;a:\\sys;a:\\bin;a:\\etc\n") + ["run 60"]
    for index, line in enumerate(lines):
        waits = line.startswith("\t")
        line = line.lstrip("\t")
        if not waits:
            steps += typed("cls\n") + ["run 60"]
        for part in re.split(r"(<\w+>)", line):
            key = part[1:-1]
            if key in ("z", "c"):
                steps += ["press ctrl 71", "run 4", "tap " + ("z 2a" if key == "z" else "c 2c"), "run 4",
                          "release ctrl 71", "run 4"]
            elif part.startswith("<"):
                steps += make_scripts.tap(*NAMED[key], 6)
            else:
                steps += typed(part)
        if line != " " and not line.endswith("<c>"):
            steps += typed("\n")
        steps += [f"run {pause}", f"snap s{index}"]
    return "\n".join(steps) + "\n"


def cells(left, right):
    return sorted({(at % 0x20000 // 2048, at % 128) for at in range(0x40000)
                   if at % 0x20000 < 31 * 2048 and left[at] != right[at]})


def is_cursor(screens, differ):
    """One cell, full in both planes on one side and empty on the other."""
    if len(differ) != 1:
        return False
    row, column = differ[0]
    places = [plane * 0x20000 + (row * 16 + line) * 128 + column for plane in range(2) for line in range(16)]
    return {bytes(screen[at] for at in places) for screen in screens} == {b"\xff" * 32, b"\0" * 32}


def run(xnr, out, group):
    out = os.path.join(out, group)
    shutil.rmtree(out, ignore_errors=True)
    os.makedirs(os.path.join(out, "m3"))
    lines = GROUPS[group]
    image = disk_image(b"HU", "NOTHING", False, False, False, False)
    at = image.index(b"ECHO OFF\r\nNOTHING\r\n")
    image[at:at + 19] = b"\r\n" * 9 + b"\n"
    for name, data in FILES.items():
        inject(image, data, name)
    for name in ("m0", "m3"):
        with open(os.path.join(out, name + ".xdf"), "wb") as handle:
            handle.write(image)
    for name, first in (("m0", 1500), ("m3", 1500)):
        with open(os.path.join(out, name + ".txt"), "w", encoding="utf-8", newline="\n") as handle:
            handle.write(script(lines, first, PAUSE.get(group, 200)))
    commands = [
        [sys.executable, os.path.join(ROOT, "tools", "oracle", "scenario.py"), "--disk", os.path.join(out, "m0.xdf"),
         "--script", os.path.join(out, "m0.txt"), "--out", os.path.join(out, "m0"),
         "--keep", os.path.join(out, "m0-end.xdf")],
        [xnr, "scenario", "--m3", "--script", os.path.join(out, "m3.txt"), "--out", os.path.join(out, "m3"),
         "--path", "A:\\;A:\\SYS;A:\\BIN;A:\\BASIC2;A:\\ETC;", "--drive", os.path.join(out, "m3.xdf"), "--writable",
         "--cgrom", os.path.join(ROOT, "keropi", "cgrom.dat"), "\\COMMAND.X"]]
    said = [f"== {group}"]
    with concurrent.futures.ThreadPoolExecutor() as pool:
        for done in pool.map(lambda command: subprocess.run(command, capture_output=True, timeout=500), commands):
            if done.returncode:
                said.append(done.stderr.decode("utf-8", "replace").strip()[-300:])
    for index, line in enumerate(lines):
        screens = []
        for name in ("m0", "m3"):
            path = os.path.join(out, name, f"s{index}-text.bin")
            if os.path.exists(path):
                with open(path, "rb") as handle:
                    screens.append(handle.read())
        if len(screens) < 2:
            said.append(f"{index:2} {line!r}: not there")
            continue
        differ = cells(*screens)
        what = "same" if not differ else f"cursor at {differ[0]}" if is_cursor(screens, differ) else f"{len(differ)} cells differ: {differ[:6]}"
        said.append(f"{index:2} {line!r}: {what}")
    folders = []
    for name in ("m0-end", "m3"):
        path = os.path.join(out, name + ".xdf")
        if os.path.exists(path):
            with open(path, "rb") as handle:
                unpack(handle.read(), os.path.join(out, name + "-files"))
            files = {}
            for at, _, names in os.walk(os.path.join(out, name + "-files")):
                for file in names:
                    with open(os.path.join(at, file), "rb") as handle:
                        files[os.path.relpath(os.path.join(at, file), out).split(os.sep, 1)[1]] = handle.read()
            folders.append(files)
    if len(folders) == 2:
        names = sorted(name for name in folders[0].keys() | folders[1].keys() if folders[0].get(name) != folders[1].get(name))
        said.append(f"files: {len(folders[0])} and {len(folders[1])}, {'different: ' + ', '.join(names) if names else 'all the same'}")
    return "\n".join(said)


def main():
    xnr, out = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    with concurrent.futures.ThreadPoolExecutor() as pool:
        for said in pool.map(lambda group: run(xnr, out, group), sys.argv[3:] or GROUPS):
            print(said, flush=True)


if __name__ == "__main__":
    main()
