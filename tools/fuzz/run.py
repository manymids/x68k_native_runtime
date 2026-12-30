"""Give XNR what is wrong, and see that the host stays whole (T-SEC-002).

    python tools/fuzz/run.py XNR.EXE [--part NAME]... [--seconds N | --cases N] [--seed N] [--keep FOLDER] [--adb]

The parts:

    each      every DOS, IOCS and floating point number once, with zeros: XNR
              answers what `describe` offers, and says so of all others
    programs  random calls, damaged programs and noise, through `xnr invoke`; one
              in 20 asks for every time there is, and has to answer it twice alike
    disks     the same programs with a damaged disk image as drive B
    requests  damaged requests to `xnr invoke`, and ones for more than is allowed
    play      the same programs through `xnr play`, with noise as its input
    mcp       the same programs through `xnr mcp`, with calls that are wrong

A case fails when XNR panics or crashes, hangs, answers what is no answer, shows
a file it may not read or changes one it may not write. A failure names its
seed: `--part NAME --seed N --cases 1` makes the same case again.

Use a build that checks its sums (target/debug/xnr.exe). Without --seconds the
number of cases is fixed, so two runs try the same.

With --adb it runs on the phone that adb finds, and XNR.EXE is the one for it.
It stays in a folder of its own in /data/local/tmp and takes that away.
"""
import argparse
import base64
import concurrent.futures
import hashlib
import json
import os
import queue
import random
import re
import shlex
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [HERE, os.path.join(os.path.dirname(HERE), "service")]
import guests  # noqa: E402
from client import check, schema  # noqa: E402
from damage import damaged_calls, damaged_lines, damaged_request, greedy_request  # noqa: E402

SECRET = b"SECRET-CONTENT"
CASES = {"each": 0, "programs": 400, "disks": 200, "requests": 400, "play": 80, "mcp": 60}
# Offered, but these answer by their arguments, and not zeros: reports/p7-calls.md.
ALLOWED = {"wall_ms": 400, "output_bytes": 20000, "written_bytes": 20000, "created_files": 10}
NOT_WITH_ZEROS = {"dos": {0xF3, 0xF4}, "iocs": {0x30, 0x40, 0x41, 0x44, 0x45, 0x46, 0x47, 0x4A, 0x4E, 0x81}, "fe": set()}
# A panic, and what a shell says of SIGILL, SIGABRT, SIGBUS, SIGFPE and SIGSEGV.
CRASHES = (101, 132, 134, 135, 136, 139)
LATE = 30
KEPT = ("tools", "input", "secret")


class Wrong(Exception):
    pass


def expect(fits, why):
    if not fits:
        raise Wrong(why)


def kept(folder):
    """What the files of a folder hold, and when they were written."""
    found = {}
    for at, folders, files in os.walk(folder):
        for name in folders:
            found[os.path.join(at, name)] = None
        for name in files:
            path = os.path.join(at, name)
            with open(path, "rb") as handle:
                found[path] = (hashlib.sha256(handle.read()).hexdigest(), os.stat(path).st_mtime_ns)
    return found


def whole(code, errors):
    """Neither a panic nor a crash. Windows gives those codes from 0xC0000000."""
    expect(b"panicked" not in errors, f"a panic: {errors[-400:]!r}")
    expect(code is not None and 0 <= code < 0x80000000 and code not in CRASHES, f"ended with {code}: {errors[-400:]!r}")


class Here:
    """This computer."""

    def __init__(self, xnr):
        self.xnr = xnr

    def place(self, case, name):
        return case.at(name)

    def put(self, case):
        pass

    def command(self, *words):
        return [self.xnr, *words]

    def stays(self, case):
        return [kept(case.at(name)) for name in KEPT] + [sorted(os.listdir(case.root))]

    def work(self, case):
        return os.listdir(case.at("work"))

    def disk(self, case):
        with open(case.at("DISK.XDF"), "rb") as handle:
            return hashlib.md5(handle.read()).hexdigest(), os.path.getsize(case.at("DISK.XDF"))

    def take(self, case):
        pass

    def close(self):
        pass


class Phone:
    """What adb finds. A crash there ends with 128 and the number of the signal."""

    def __init__(self, xnr, root):
        self.root = "/data/local/tmp/" + os.path.basename(root)
        self.shell(f"mkdir {self.root}")
        subprocess.run(["adb", "push", xnr, f"{self.root}/xnr"], check=True, capture_output=True)
        self.shell(f"chmod 755 {self.root}/xnr")

    def shell(self, line):
        return subprocess.run(["adb", "shell", "-T", line], check=True, capture_output=True, stdin=subprocess.DEVNULL).stdout.decode()

    def place(self, case, name):
        return f"{self.root}/{os.path.basename(case.root)}/{name}"

    def put(self, case):
        # adb leaves out folders with nothing in them.
        subprocess.run(["adb", "push", case.root, self.root], check=True, capture_output=True)
        self.shell(f"cd {self.place(case, '.')} && mkdir -p work out")

    def command(self, *words):
        # adb throws away what it has not sent when the program has ended.
        return ["adb", "shell", "-T", " ".join(map(shlex.quote, (f"{self.root}/xnr", *words))) + "; code=$?; sleep 0.3; exit $code"]

    def stays(self, case):
        place = self.place(case, ".")
        return [self.shell(f"cd {place} && find {name} -exec stat -c '%n %s %Y' {{}} + && find {name} -type f -exec md5sum {{}} +").split("\n") for name in KEPT] \
            + [self.shell(f"ls {place}").split()]

    def work(self, case):
        return self.shell(f"ls {self.place(case, 'work')}").split()

    def disk(self, case):
        found = self.shell(f"cd {self.place(case, '.')} && md5sum DISK.XDF && stat -c %s DISK.XDF").split()
        return found[0], int(found[2])

    def take(self, case):
        self.shell(f"rm -rf {self.place(case, '.')[:-2]}")

    def close(self):
        subprocess.run(["adb", "shell", "-T", f"rm -rf {self.root}"], stdin=subprocess.DEVNULL)


class Case:
    """One place of its own: the tools, a file to read, and a secret beside them."""

    def __init__(self, bench, part, seed):
        self.bench, self.seed, self.rng = bench, seed, random.Random(f"{part} {seed}")
        self.root = os.path.join(bench.root, f"{part}{seed}")
        for name in ("tools", "input", "secret", "work", "out"):
            os.makedirs(os.path.join(self.root, name))
        self.write("input/IN.TXT", b"in")
        self.write("secret/S.TXT", SECRET)

    def at(self, name):
        return os.path.join(self.root, name)

    def write(self, name, data):
        with open(self.at(name), "wb") as handle:
            handle.write(data)

    def stays(self):
        """What may not change, as it is now."""
        return self.bench.host.stays(self)

    def config(self, program, disk=False):
        config = {
            "schema_version": 1, "work_root": "work",
            "applications": {"p": {"drive": "D", "mount": "tools", "program": program, "mounts": ["input", "out"],
                                   "env": {"FIXED": "1"}}},
            "mounts": {"secret": {"kind": "folder", "path": "secret", "access": "ro"},
                       "tools": {"kind": "folder", "path": "tools", "access": "ro"},
                       "input": {"kind": "folder", "path": "input", "access": "ro"},
                       "out": {"kind": "image", "path": "DISK.XDF", "access": "rw"} if disk else {"kind": "work"}},
            "limits": ALLOWED,
        }
        self.write("c.json", json.dumps(config).encode())

    def request(self, access="rw"):
        return {"schema_version": 1, "request_id": "f", "application": "p", "mode": "app-only", "profile": "xvi-human302",
                "time_policy": "deterministic-test", "args": [self.rng.choice("elwx")], "env": {}, "stdin_base64": "AAEC",
                "mounts": [{"drive": "A", "ref": "input", "access": "ro"}, {"drive": "B", "ref": "out", "access": access}],
                "limits": {}}

    def invoke(self, data):
        """The result, which is one whatever came in."""
        try:
            done = subprocess.run(self.bench.host.command("invoke", "--config", self.bench.host.place(self, "c.json")), input=data, capture_output=True, timeout=LATE)
        except subprocess.TimeoutExpired:
            raise Wrong("it does not end") from None
        whole(done.returncode, done.stderr)
        expect(done.returncode == 0, f"exit code {done.returncode}: {done.stderr[-300:]!r}")
        result = json.loads(done.stdout)
        check(result, self.bench.rule)
        expect((result["status"] == "exited") == (result["guest_exit_code"] is not None), "an exit code and no end, or the other way")
        expect(result["usage"]["wall_ns"] < 5_000_000_000, "far past its time")
        self.hides(done.stdout)
        expect(not self.bench.host.work(self), "work is left")
        return result

    def hides(self, said):
        """Neither the secret nor where the files of the host are, in Base64 either."""
        for held in [said, *(base64.b64decode(word + b"=" * (-len(word) % 4)) for word in re.findall(rb"[A-Za-z0-9+/]{16,}", said) if len(word) % 4 != 1)]:
            expect(SECRET not in held and SECRET.hex().encode() not in held.lower(), "the secret is out")
        place = os.path.basename(self.bench.root).encode()
        expect(place not in said, "a path of the host is out")

    def program(self, files=0.0):
        if self.rng.random() < files:
            kind, suffix, data = "files", "X", guests.files(self.rng)
        else:
            kind, suffix, data = guests.any_program(self.rng, self.bench.offered, self.bench.whole)
        name = f"P.{suffix}"
        self.write(f"tools/{name}", data)
        return kind, name

    def ready(self):
        """All is written."""
        self.bench.host.put(self)

    def close(self):
        # A guest may have made a file one that is only read.
        for at, folders, files in os.walk(self.root):
            for name in folders + files:
                os.chmod(os.path.join(at, name), 0o700)
        shutil.rmtree(self.root)


def programs(case):
    if case.seed % 20 == 0:
        kind, name = "times", "P.X"
        case.write("tools/P.X", guests.times(case.rng))
    else:
        kind, name = case.program()
    case.config(name)
    case.ready()
    before, data = case.stays(), json.dumps(case.request()).encode()
    result = case.invoke(data)
    if kind == "times":
        expect(result["status"] == "exited", f"it does not come to its end: {result['status']}")
    if kind == "times" or case.rng.random() < 0.5:
        if kind in ("times", "files", "calls"):
            # The time of a file goes in steps of two seconds: be in another.
            time.sleep(2.1 - time.time() % 2)
        same(result, case.invoke(data))
    expect(case.stays() == before, "a file outside has changed")
    return f"{kind} {result['status']}"


def same(one, two):
    """T-OBS-001, but for a run that its time has ended."""
    if "timeout" in (one["status"], two["status"]):
        return
    for result in (one, two):
        result["usage"].pop("wall_ns")
        result.pop("run_id", None)
    expect(one == two, "the second run is another")


def disks(case):
    kind, name = case.program(files=0.6)
    case.config(name, disk=True)
    data = guests.damaged_disk(case.rng, guests.disk())
    case.write("DISK.XDF", data)
    case.ready()
    before, disk = case.stays(), case.bench.host.disk(case)
    access = case.rng.choice(["ro", "rw", "rw"])
    result = case.invoke(json.dumps(case.request(access)).encode())
    after = case.bench.host.disk(case)
    expect(after[1] == len(data), "the disk has another size")
    expect(access == "rw" or after == disk, "a disk that is only read has changed")
    expect(case.stays() == before, "a file outside has changed")
    return f"{kind} {result['status']}{'' if after == disk else ', written'}"


def requests(case):
    case.write("tools/TOOL.X", case.bench.tool)
    case.config("TOOL.X")
    case.ready()
    before = case.stays()
    base = case.request()
    base["args"] = [case.rng.choice("eiwlofrnmkxu")]
    refusal = None
    if case.rng.random() < 0.25:
        data, refusal = greedy_request(case.rng, base, ALLOWED)
    else:
        data = damaged_request(case.rng, base)
    result = case.invoke(data)
    expect(case.stays() == before, "a file outside has changed")
    if refusal:
        reason = result["diagnostics"].get("reason") if isinstance(result["diagnostics"], dict) else result["diagnostics"]
        expect(result["status"] == "invalid_request" and refusal in json.dumps(reason), f"it may not have that, but: {result['status']} {reason} {data!r}")
        return "asked for more, " + refusal
    return result["status"]


def reader(stream, put):
    """Messages of `xnr play`, one by one, then None; or why they are none."""
    def go():
        try:
            while head := stream.read(16):
                expect(len(head) == 16, "a message without its head")
                kind, (first, frame, size) = head[:4], struct.unpack("<III", head[4:])
                expect(kind in (b"XNRP", b"XNRS", b"XNRE"), f"no message: {head!r}")
                body = stream.read(size)
                expect(len(body) == size, "a message that is cut")
                expect(kind != b"XNRP" or size == (first & 0xFFFF) * (first >> 16) * 2, "a picture of another size")
                put((kind, body))
            put(None)
        except Wrong as why:
            put(why)
    threading.Thread(target=go, daemon=True).start()


def shut(stream):
    """Close it, though what is still in it can go nowhere."""
    try:
        stream.close()
    except OSError:
        pass


def play(case):
    kind, name = case.program()
    rng = case.rng
    writable = rng.random() < 0.5
    options = [word for word in ("--fast", "--sound") if rng.random() < 0.6]
    host = case.bench.host
    case.ready()
    before = case.stays()
    child = subprocess.Popen(host.command("play", *options, "--drive", host.place(case, "tools"), *(["--writable"] if writable else []), name),
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    messages, errors = queue.Queue(), []
    reader(child.stdout, messages.put)
    listener = threading.Thread(target=lambda: errors.append(child.stderr.read()), daemon=True)
    listener.start()
    try:
        try:
            for line in damaged_lines(rng):
                child.stdin.write(line)
                child.stdin.flush()
                time.sleep(rng.choice([0, 0, 0.01, 0.03]))
            if rng.random() < 0.5:
                child.stdin.write(b"\nresume\nquit\n")
                child.stdin.flush()
            child.stdin.close()
        except OSError:
            pass  # The program has ended by itself.
        found, last = 0, None
        while True:
            try:
                message = messages.get(timeout=LATE)
            except queue.Empty:
                raise Wrong("it does not end") from None
            if isinstance(message, Wrong):
                raise message
            if message is None:
                break
            expect(last != b"XNRE", "a message after the last")
            found, last = found + 1, message[0]
        code = child.wait(LATE)
    except subprocess.TimeoutExpired:
        raise Wrong("it does not end") from None
    finally:
        child.kill()
        child.wait()
        shut(child.stdin)
        listener.join(LATE)
    whole(code, b"".join(errors))
    expect(last == b"XNRE" or not found and code, "it ended and did not say why")
    after = case.stays()
    expect(after[1:] == before[1:] and (writable or after == before), "a file outside has changed")
    return f"{kind} {'played' if found else 'refused'}"


def mcp(case):
    kind, name = case.program()
    rng, host = case.rng, case.bench.host
    case.ready()
    before = case.stays()
    child = subprocess.Popen(host.command("mcp", "--layers", "l0,l1,l2", "--allow-write", "--out", host.place(case, "out"), "--call-seconds", "1",
                                          "--drive", host.place(case, "tools"), name), stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    lines, errors = queue.Queue(), []
    threading.Thread(target=lambda: ([lines.put(line) for line in child.stdout], lines.put(None)), daemon=True).start()
    listener = threading.Thread(target=lambda: errors.append(child.stderr.read()), daemon=True)
    listener.start()
    waiting, said, refused = set(), b"", False
    try:
        for number, line in damaged_calls(rng, case.bench.tools):
            try:
                child.stdin.write(line + b"\n")
                child.stdin.flush()
            except OSError:
                refused = True
                break
            if number is not None:
                waiting.add(number)
        while waiting:
            try:
                line = lines.get(timeout=LATE)
            except queue.Empty:
                raise Wrong(f"no answer to {sorted(waiting)}") from None
            if line is None:
                refused = True
                break
            said += line
            answer = json.loads(line)
            expect(isinstance(answer, dict) and answer.get("jsonrpc") == "2.0", f"no answer: {line[:200]!r}")
            if answer.get("id") is not None:
                expect(answer["id"] in waiting, f"a second answer to {answer['id']}")
                waiting.discard(answer["id"])
        try:
            child.stdin.close()
        except OSError:
            pass
        code = child.wait(LATE)
    except subprocess.TimeoutExpired:
        raise Wrong("it does not end when the client leaves") from None
    finally:
        child.kill()
        child.wait()
        shut(child.stdin)
        listener.join(LATE)
    whole(code, b"".join(errors))
    # A program that cannot be loaded is no server; a server answers all.
    expect(not refused or code and not said, f"it left {len(waiting)} without an answer: {b''.join(errors)[-300:]!r}")
    case.hides(said)
    expect(case.stays() == before, "a file outside has changed")
    return f"{kind} {'refused' if refused else 'answered'}"


def each(case):
    """One of the 768 numbers."""
    kind, number = case.bench.numbers.pop()
    case.write("tools/P.X", guests.one_call(kind, number))
    case.config("P.X")
    case.ready()
    result = case.invoke(json.dumps(case.request()).encode())
    answered = result["status"] != "unsupported"
    offered = number in case.bench.offered[kind]
    wanted = offered and number not in NOT_WITH_ZEROS[kind]
    expect(answered == wanted, f"{kind} ${number:02X} is {'' if offered else 'not '}offered, and with zeros it ends as {result['status']}")
    return f"{kind} {'answered' if answered else 'unsupported'}"


PARTS = {"each": each, "programs": programs, "disks": disks, "requests": requests, "play": play, "mcp": mcp}


class Bench:
    def __init__(self, host, root):
        self.host, self.root, self.rule, self.whole = host, root, schema("result"), guests.seeds()
        with open(os.path.join(guests.ROOT, "tests", "guest", "service", "tool.x"), "rb") as handle:
            self.tool = handle.read()
        with open(os.path.join(guests.ROOT, "crates", "xnr-cli", "src", "mcp", "tools.json"), encoding="utf-8") as handle:
            self.tools = json.load(handle)
        self.offered, self.numbers = {}, []
        case = Case(self, "describe", 0)
        case.write("tools/TOOL.X", self.tool)
        case.config("TOOL.X")
        case.ready()
        done = subprocess.run(host.command("describe", "--config", host.place(case, "c.json")), stdin=subprocess.DEVNULL, capture_output=True, check=True)
        for kind, numbers in json.loads(done.stdout)["calls"].items():
            self.offered[kind] = {int(number, 16) & 0xFF for number in numbers}
        host.take(case)
        case.close()
        self.numbers = [(kind, number) for kind in ("dos", "iocs", "fe") for number in range(256)]

    def one(self, part, seed):
        case = Case(self, part, seed)
        try:
            try:
                said = PARTS[part](case), None
            finally:
                self.host.take(case)
        except Exception as error:  # Whatever it is, the other cases go on.
            said = "WRONG", f"{part} {seed}: {error!r}"
        if said[1] and self.keep:
            shutil.copytree(case.root, os.path.join(self.keep, f"{part}{seed}"), dirs_exist_ok=True)
        case.close()
        return said


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("xnr")
    parser.add_argument("--part", action="append", choices=PARTS)
    parser.add_argument("--seconds", type=float)
    parser.add_argument("--cases", type=int)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--keep")
    parser.add_argument("--adb", action="store_true")
    options = parser.parse_args()
    # Half of the processors: the limits of time are a part of what is looked at.
    workers = 4 if options.adb else max(2, (os.cpu_count() or 4) // 2)
    failed = 0
    with tempfile.TemporaryDirectory(prefix="xnr-fuzz-") as root, concurrent.futures.ThreadPoolExecutor(workers) as pool:
        xnr = os.path.abspath(options.xnr)
        host = Phone(xnr, root) if options.adb else Here(xnr)
        try:
            bench = Bench(host, root)
            bench.keep = options.keep
            for part in options.part or PARTS:
                start, seed, counts, wrong = time.time(), options.seed, {}, []
                end = start + options.seconds if options.seconds and part != "each" else None
                left = len(bench.numbers) if part == "each" else options.cases or CASES[part]
                while time.time() < end if end else left:
                    size = workers * 8 if end else min(left, 200)
                    for what, why in pool.map(lambda n: bench.one(part, n), range(seed, seed + size)):
                        counts[what] = counts.get(what, 0) + 1
                        if why:
                            wrong.append(why)
                    seed, left = seed + size, left - size
                print(f"{part}: {sum(counts.values())} cases, {len(wrong)} wrong, {time.time() - start:.0f} s: "
                      + ", ".join(f"{what} {count}" for what, count in sorted(counts.items())), flush=True)
                for why in wrong[:8]:
                    print("  " + why)
                failed += len(wrong)
        finally:
            host.close()
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
