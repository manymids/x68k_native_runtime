"""S1 programs as services: call them from outside and compare with M0 (SVC-005).

    python tools/service/check.py XNR.EXE PROGRAMS M0_TABLES

PROGRAMS is a folder with the ten programs, taken from the user's own disk, and
M0_TABLES has NAME.bin of the S1 guests on M0 (tools/oracle/text_vram.py). Each
case of FIND, SORT, FC and COPYALL is one request. Drive A is a read-only
folder with the files the guests make; COPYALL writes to a work mount, and its
files are compared too. Then a run is ended by its time and one is cancelled.
"""
import concurrent.futures
import json
import os
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [HERE, os.path.join(os.path.dirname(HERE), "s1")]
from build import NAMES  # noqa: E402
from client import Client, artifacts, stdout  # noqa: E402
from run68 import cases, files  # noqa: E402
from show import records  # noqa: E402

# COPYALL /t copies what is newer than its copy, and on M0 the copies of the
# cases before are there. Here each run has a new folder.
NEEDS_EARLIER = {("copyall", "/t *.TXT B:\\")}
PROGRAMS = ("find", "sort", "fc", "copyall")


def words(line):
    """The arguments of a line, those in quotes in one piece."""
    found, quote = [""], None
    for char in line:
        if char == " " and not quote:
            found.append("")
            continue
        quote = None if char == quote else quote or (char if char in "\"'" else None)
        found[-1] += char
    return [word for word in found if word]


def total(data):
    """The sum that s1.c keeps of a file."""
    value = 0
    for byte in data:
        value = (value * 33 + byte) & 0xFFFFFFFF
    return value


def configuration(folder, programs):
    allowed = ["input", "out"]
    config = {
        "schema_version": 1, "work_root": "work",
        "applications": {f"s1.{name}": {"drive": "D", "mount": "programs", "program": f"{name.upper()}.X",
                                        "mounts": allowed} for name in PROGRAMS},
        "mounts": {"programs": {"kind": "folder", "path": programs, "access": "ro"},
                   "input": {"kind": "folder", "path": "input", "access": "ro"}, "out": {"kind": "work"}},
        "limits": {"wall_ms": 60000},
    }
    path = os.path.join(folder, "config.json")
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(config, handle)
    return path


def compare(client, tables, folder, name):
    kept = records(os.path.join(tables, f"{name}.bin"))
    wanted = [record for record in kept if record[0].startswith("case")]
    on_b = {what: text for what, _, text in kept if what.startswith("B:")}
    mounts = [("A", "input", "ro")] + ([("B", "out", "rw")] if name == "copyall" else [])
    lines, same, asked, made = [], 0, 0, {}
    for (args, source), (what, state, text) in zip(cases()[NAMES.index(name)], wanted):
        if (name, args.decode("cp932")) in NEEDS_EARLIER:
            continue
        asked += 1
        # The guest of M0 stands in \S1, and a request at the top.
        text = text.replace("A:\\S1\\", "A:\\")
        given = None
        if source:
            with open(os.path.join(folder, source.decode()), "rb") as handle:
                given = handle.read()
        found = client.invoke(f"s1.{name}", words(args.decode("cp932")), given, mounts)
        shown = (found["status"], found["guest_exit_code"], stdout(found).decode("cp932", "backslashreplace"))
        made.update(artifacts(found))
        if shown == ("exited", int(state.split()[1]), text):
            same += 1
        else:
            lines.append(f"  {what} [{args.decode('cp932')}]: {shown}\n    M0 {state} {text!r}")
    for path, data in sorted(made.items()):
        end = f"size {len(data)} sum {total(data):08x}"
        if not on_b.get(path, "").endswith(end):
            lines.append(f"  {path}: {end}, M0 {on_b.get(path)}")
    files_text = f", {len(made)} files made" if made else ""
    return [f"{name}: {same} of {asked} cases as on M0{files_text}", *lines]


def endings(client):
    """A long sort, ended by its time and by a cancel."""
    lines = []
    big = b"".join(b"%06d\r\n" % (n * 7919 % 1000003) for n in range(4000))
    found = client.invoke("s1.sort", stdin=big, limits={"wall_ms": 50})
    if (found["status"], found["guest_exit_code"]) != ("timeout", None):
        lines.append(f"timeout: {found['status']}")
    request = client.request("s1.sort", stdin=big)
    child = client.start(request)
    time.sleep(0.2)
    client.cancel(child, request)
    start = time.monotonic()
    found = client.result(child, request)
    if found["status"] != "cancelled" or time.monotonic() - start > 3:
        lines.append(f"cancel: {found['status']}")
    return lines or ["a timeout and a cancel: as they should be"]


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    xnr, programs, tables = map(os.path.abspath, sys.argv[1:4])
    with tempfile.TemporaryDirectory() as folder:
        os.mkdir(os.path.join(folder, "input"))
        os.mkdir(os.path.join(folder, "work"))
        given = os.path.join(folder, "input")
        files(given)
        client = Client(xnr, configuration(folder, programs))
        found = client.describe()
        print("describe:", len(found["applications"]), "applications,", len(found["calls"]["dos"]), "DOS calls")
        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            for lines in pool.map(lambda name: compare(client, tables, given, name), PROGRAMS):
                print("\n".join(lines))
        print("\n".join(endings(client)))
        left = os.listdir(os.path.join(folder, "work"))
        print("work folders left:", len(left))


if __name__ == "__main__":
    main()
