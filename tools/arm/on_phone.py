"""`xnr scenario` on an Android device: takes the arguments of xnr, copies the
files they name to the device, runs xnr there and brings the results back.

    python tools/s2/m3.py tools/arm/on_phone.py OUT

    XNR_SERIAL   the device, as `adb devices` names it
    XNR_PHONE    the folder on the device that holds `xnr`; everything stays in it
    ADB          the program adb, if it is not in the path
    XNR_TIMES    a file that gets a line for each run: the script, the seconds,
                 the processor's seconds and the most memory in KiB

What it copies is removed from the device again.
"""
import os
import shlex
import subprocess
import sys
import tempfile
import uuid

ADB = [os.environ.get("ADB", "adb"), "-s", os.environ["XNR_SERIAL"]]
PHONE = os.environ["XNR_PHONE"]
# Looks at xnr twenty times a second: the most memory never goes down, and the
# time of the processor is short by a twentieth of a second at most.
WATCH = """start=$(cat /proc/uptime); start=${start%% *}
"$@" & pid=$!
while [ -d /proc/$pid ] && now=$(cat /proc/$pid/stat 2>/dev/null) && [ -n "$now" ]; do
  held=$(grep VmHWM /proc/$pid/status 2>/dev/null); [ -n "$held" ] && { stat=$now; most=$held; }
  sleep 0.05
done
wait $pid; code=$?
end=$(cat /proc/uptime); end=${end%% *}
set -- ${stat##*)}; echo "$start $end ${12} ${13} ${most#*:}" > "$0"
exit $code
"""


def adb(*words, **options):
    return subprocess.run([*ADB, *words], stdin=subprocess.DEVNULL, encoding="utf-8", errors="replace", **options)


def shell(*words, **options):
    return adb("shell", " ".join(map(shlex.quote, words)), **options)


def main():
    words = sys.argv[1:]
    room = f"{PHONE}/{uuid.uuid4().hex[:12]}"
    done = None
    try:
        shell("mkdir", "-p", f"{room}/out", check=True)
        out = script = None
        for index, word in enumerate(words[:-1]):
            given = words[index + 1]
            if word == "--out":
                out, words[index + 1] = given, f"{room}/out"
            elif word in ("--script", "--cgrom", "--drive"):
                script = given if word == "--script" else script
                there = f"{room}/{word[2:]}" + (".xdf" if word == "--drive" and os.path.isfile(given) else "")
                adb("push", given, there, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                words[index + 1] = there
        with tempfile.TemporaryDirectory() as folder:
            watch = os.path.join(folder, "watch")
            with open(watch, "w", newline="\n") as handle:
                handle.write(WATCH)
            adb("push", watch, f"{room}/watch", check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        # The shell takes the text of the file as its program, and the name of
        # the report as $0.
        line = " ".join(map(shlex.quote, [f"{PHONE}/xnr", *words]))
        done = adb("shell", f'sh -c "$(cat {room}/watch)" {room}/used {line}', capture_output=True)
        sys.stdout.write(done.stdout)
        sys.stderr.write(done.stderr)
        used = shell("cat", f"{room}/used", capture_output=True).stdout.split()
        if len(used) >= 5 and "XNR_TIMES" in os.environ:
            seconds = float(used[1]) - float(used[0])
            with open(os.environ["XNR_TIMES"], "a", encoding="utf-8") as handle:
                handle.write(f"{os.path.basename(script or '-')} {seconds:.2f} {(int(used[2]) + int(used[3])) / 100:.2f} {used[4]}\n")
        if out:
            os.makedirs(out, exist_ok=True)
            adb("pull", f"{room}/out/.", out, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    finally:
        shell("rm", "-rf", room)
    return done.returncode


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stderr.reconfigure(encoding="utf-8")
    sys.exit(main())
