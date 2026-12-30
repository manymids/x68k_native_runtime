"""Build the tests for a target of Linux on Windows and run them in WSL, through
QEMU when they are for ARM. Or build them for Android and run them on a device.

    python tools/arm/test.py TARGET [--qemu FILE] [--distro NAME] [--slowness N] [-- FILTER...]
    python tools/arm/test.py TARGET --phone SERIAL [--adb FILE] [--slowness N] [-- FILTER...]

For Linux the linker is the one that comes with Rust; for Android name that of
the NDK in CARGO_TARGET_..._LINKER. FILTER goes to the tests. On a device all is
put in a folder of its own, the ROMs and the disk that the tests read too, and
is removed at the end.
"""
import argparse
import json
import os
import subprocess
import sys
import tempfile
import uuid

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def in_wsl(path):
    drive, rest = os.path.splitdrive(os.path.abspath(path))
    return "/mnt/" + drive[0].lower() + rest.replace("\\", "/")


def on_phone(adb, programs, names, options):
    room = f"/data/local/tmp/xnr-tests-{uuid.uuid4().hex[:12]}"

    def push(path, there):
        subprocess.run([*adb, "push", path, f"{room}/{there}"], check=True, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL)

    crates = " ".join(f"{room}/repo/crates/{name}" for name in sorted(os.listdir(os.path.join(ROOT, "crates"))))
    try:
        subprocess.run([*adb, "shell", f"mkdir -p {room} && chmod 700 {room} && mkdir -p {room}/bin {room}/tmp "
                        f"{room}/repo/keropi {room}/repo/tools/arm {room}/repo/reports/raw/regbase {crates}"], check=True)
        push(os.path.join(ROOT, "tests"), "repo/tests")
        push(os.path.join(ROOT, "tools", "arm", "run_tests.sh"), "repo/tools/arm/run_tests.sh")
        for name in ("keropi/IPLROMXV.DAT", "keropi/cgrom.dat", "HUMAN302.XDF", "reports/raw/regbase/run1_ram.bin"):
            if os.path.exists(os.path.join(ROOT, name)):
                push(os.path.join(ROOT, name), f"repo/{name}")
        for name in names:
            push(programs[name], f"bin/{name}")
        with tempfile.TemporaryDirectory() as folder:
            listed = os.path.join(folder, "list")
            with open(listed, "w", newline="\n") as out:
                out.writelines(f"{name} {room}/bin/{name}\n" for name in names)
            push(listed, "list")
        return subprocess.run(
            [*adb, "shell", f"TMPDIR={room}/tmp BUILT_IN='{ROOT}' XNR_TEST_SLOWNESS={options.slowness} "
             f"XNR_TESTS='{' '.join(options.filter)}' sh {room}/repo/tools/arm/run_tests.sh {room}/list"],
            stdin=subprocess.DEVNULL).returncode
    finally:
        subprocess.run([*adb, "shell", f"rm -rf {room}"], stdin=subprocess.DEVNULL)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("target")
    parser.add_argument("--qemu")
    parser.add_argument("--distro", default="Ubuntu")
    parser.add_argument("--slowness", type=int, default=1, help="how many times longer the tests of time may take")
    parser.add_argument("--phone", help="the Android device, as `adb devices` names it")
    parser.add_argument("--adb", default="adb")
    parser.add_argument("filter", nargs="*")
    options = parser.parse_args()
    env = dict(os.environ)
    if "linux-musl" in options.target:
        env[f"CARGO_TARGET_{options.target.upper().replace('-', '_')}_LINKER"] = "rust-lld"
    built = subprocess.run(
        ["cargo", "test", "--release", "--locked", "--workspace", "--no-run", "--message-format=json",
         "--target", options.target], cwd=ROOT, env=env, stdout=subprocess.PIPE)
    if built.returncode:
        return built.returncode
    programs = {}
    for line in built.stdout.splitlines():
        seen = json.loads(line)
        # Examples are built too, and are no tests.
        if seen.get("executable") and seen["target"]["kind"] != ["example"]:
            name = seen["target"]["name"] + ("-test" if seen["profile"]["test"] else "")
            programs[name] = seen["executable"]
    names = sorted(programs, key=lambda name: name != "xnr")
    if names[0] != "xnr":
        sys.exit("no program xnr was built")
    if options.phone:
        return on_phone([options.adb, "-s", options.phone], programs, names, options)
    with tempfile.TemporaryDirectory() as folder:
        listed = os.path.join(folder, "list")
        with open(listed, "w", newline="\n") as out:
            out.writelines(f"{name} {in_wsl(programs[name])}\n" for name in names)
        given = [f"BUILT_IN={ROOT}", f"XNR_TEST_SLOWNESS={options.slowness}", f"XNR_TESTS={' '.join(options.filter)}"]
        script = in_wsl(os.path.join(ROOT, "tools", "arm", "run_tests.sh"))
        qemu = [in_wsl(options.qemu)] if options.qemu else []
        return subprocess.run(
            ["wsl.exe", "-d", options.distro, "-e", "env", *given, "sh", script, in_wsl(listed), *qemu],
            stdin=subprocess.DEVNULL).returncode


if __name__ == "__main__":
    sys.exit(main())
