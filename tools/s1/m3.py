"""Run the S1 guests on M3, each on folders of its own.

    python tools/s1/m3.py PROGRAMS OUT

PROGRAMS is a folder with the ten programs, taken from the user's own disk.
OUT gets NAME.bin, as tools/oracle/text_vram.py writes for M0. Then
`python tools/s1/expect.py check OUT` compares them.
"""
import concurrent.futures
import json
import os
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from build import NAMES, ROOT  # noqa: E402


def test_program():
    """Build the tests of xnr-kernel, and give the path of the program.

    XNR_KERNEL_TESTS names one that was built elsewhere, as for Linux."""
    if "XNR_KERNEL_TESTS" in os.environ:
        return os.environ["XNR_KERNEL_TESTS"]
    built = subprocess.run(["cargo", "test", "-p", "xnr-kernel", "--lib", "--no-run", "--release", "--locked",
                            "--message-format=json"], cwd=ROOT, check=True, stdout=subprocess.PIPE)
    lines = [json.loads(line) for line in built.stdout.splitlines() if line.startswith(b"{")]
    return [line["executable"] for line in lines if line.get("executable")][-1]


def run(program, programs, out, name):
    made = os.path.join(out, f"{name}-m3.bin")
    result = os.path.join(out, f"{name}.bin")
    for path in (made, result):
        if os.path.exists(path):
            os.remove(path)
    env = dict(os.environ, XNR_GUEST=os.path.join(ROOT, "tests", "guest", "s1", f"s1-{name}.x"), XNR_MARK="S1..",
               XNR_TAG=name, XNR_DRIVES="2" if name == "copyall" else "1", XNR_PROGRAMS=programs, XNR_DUMP_TVRAM=out)
    done = subprocess.run([program, "--ignored", "--exact", "run::tests::guest_from_the_environment"], env=env,
                          capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=300 * int(os.environ.get("XNR_TEST_SLOWNESS", "1")))
    if done.returncode or not os.path.exists(made):
        return f"{name}: failed\n{done.stdout[-1500:]}"
    os.replace(made, result)
    return f"{name}: ran"


def main():
    programs, out = (os.path.abspath(path) for path in sys.argv[1:3])
    os.makedirs(out, exist_ok=True)
    program = test_program()
    with concurrent.futures.ThreadPoolExecutor(5) as pool:
        lines = list(pool.map(lambda name: run(program, programs, out, name), NAMES))
    print("\n".join(lines))
    sys.exit(any("failed" in line for line in lines))


if __name__ == "__main__":
    main()
