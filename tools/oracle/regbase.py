"""Capture the T-REG-001 regression baseline on the primary oracle (arcl_windows_x68k).

Each run starts from a fresh system directory (no SRAM) and a copy of the disk, drives the
oracle over ARCL MCP, and records the first-prompt frame, screen hashes, console text,
IPLROM version bytes, registers and a main-RAM hash. Runs must agree with each other.
"""
import argparse
import datetime
import hashlib
import json
import os
import shutil
import sys
import tempfile

from mcp_stdio import Mcp

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
DEFAULT_EXE = os.path.join(ROOT, ".oracle", "arcl-build-nomcry", "arcl_windows_x68k.exe")
SHOT_FRAMES = (600, 1500, 3000)
RAM_SIZE = 2 * 1024 * 1024
PROMPT = "A>"
# 2026-01-01 00:00:00 UTC, the same start time XEiJ and Goose use under MCP/headless.
# Needs tools/oracle/patches/arcl-rtc-fixed-epoch.patch applied to the oracle.
RTC_EPOCH = "1767225600"
VOLATILE_KEYS = ("frame", "frames_used", "state", "running", "path", "elapsed_ms")


def sha256_file(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def strip_volatile(d):
    return {k: v for k, v in d.items() if k not in VOLATILE_KEYS}


def tool(mcp, name, args=None):
    payload, err = mcp.tool(name, args)
    if err:
        raise RuntimeError(f"{name} failed: {payload}")
    return payload


def one_run(exe, iplrom, cgrom, disk, shots_dir, tag):
    work = tempfile.mkdtemp(prefix="arclreg_")
    try:
        keropi = os.path.join(work, "sys", "keropi")
        os.makedirs(keropi)
        shutil.copyfile(iplrom, os.path.join(keropi, "iplrom.dat"))
        shutil.copyfile(cgrom, os.path.join(keropi, "cgrom.dat"))
        disk_copy = os.path.join(work, os.path.basename(disk))
        shutil.copyfile(disk, disk_copy)

        cmd = [exe, "--mcp", "--no-window", "--mcp-layers", "all",
               "--system-dir", os.path.join(work, "sys"), disk_copy]
        mcp = Mcp(cmd, cwd=work)
        r = {}
        try:
            mcp.initialize()
            r["status_initial"] = strip_volatile(tool(mcp, "arcl_status"))

            first = tool(mcp, "arcl_run", {"frames": SHOT_FRAMES[-1], "text_match": PROMPT})
            r["prompt"] = {"stop_reason": first.get("stop_reason"),
                           "frame": first.get("frame", first.get("frames_used")),
                           "matched_line": first.get("matched_line")}
            tool(mcp, "arcl_reset")

            shots, done = {}, 0
            for f in SHOT_FRAMES:
                tool(mcp, "arcl_run", {"frames": f - done})
                done = f
                png = os.path.join(shots_dir, f"{tag}_f{f}.png")
                tool(mcp, "arcl_screenshot", {"path": png, "inline": False})
                shots[str(f)] = sha256_file(png)
            r["screens_sha256"] = shots

            r["status_final"] = strip_volatile(tool(mcp, "arcl_status"))
            r["console"] = tool(mcp, "arcl_console_read").get("text")
            r["iplrom_ver_hex"] = tool(mcp, "arcl_read_mem", {"address": "0xFF0008", "length": 8}).get("data")
            regs = tool(mcp, "arcl_registers")
            r["registers"] = regs.get("registers", strip_volatile(regs))

            ram = b"".join(bytes.fromhex(tool(mcp, "arcl_read_mem", {"address": addr, "length": 65536})["data"])
                           for addr in range(0, RAM_SIZE, 65536))
            with open(os.path.join(shots_dir, f"{tag}_ram.bin"), "wb") as f:
                f.write(ram)
            r["ram_2mb_sha256"] = hashlib.sha256(ram).hexdigest()
        finally:
            mcp.close()
        return r
    finally:
        shutil.rmtree(work, ignore_errors=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--disk", default=os.path.join(ROOT, "HUMAN302.XDF"))
    ap.add_argument("--iplrom", default=os.path.join(ROOT, "keropi", "IPLROMXV.DAT"))
    ap.add_argument("--cgrom", default=os.path.join(ROOT, "keropi", "cgrom.dat"))
    ap.add_argument("--exe", default=DEFAULT_EXE)
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--shots", default=os.path.join(ROOT, "reports", "raw", "regbase"))
    ap.add_argument("--out", default=os.path.join(ROOT, "reports", "p0-oracle-baseline.json"))
    a = ap.parse_args()

    os.makedirs(a.shots, exist_ok=True)
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    runs = [one_run(a.exe, a.iplrom, a.cgrom, a.disk, a.shots, f"run{i + 1}") for i in range(a.runs)]
    canon = [json.dumps(r, sort_keys=True) for r in runs]
    consistent = all(c == canon[0] for c in canon)

    doc = {
        "test_id": "T-REG-001",
        "captured": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
        "oracle": {
            "name": "arcl_windows_x68k",
            "commit": "33aa15b7a57db4bc1a8ef2abe93783d51952c555",
            "build": "Release, PX68K_ENABLE_NATIVE_SPRITE=OFF, PX68K_ENABLE_NATIVE_3D=OFF, NO_MERCURY",
            "patches": ["tools/oracle/patches/arcl-rtc-fixed-epoch.patch"],
            "exe_sha256": sha256_file(a.exe),
        },
        "config": {
            "machine": "X68000 XVI class, MC68000 10MHz, no FPU, 2MB RAM, no SRAM at start",
            "rtc_epoch_unix": int(RTC_EPOCH),
            "iplrom_sha256": sha256_file(a.iplrom),
            "cgrom_sha256": sha256_file(a.cgrom),
            "disk_sha256": sha256_file(a.disk),
        },
        "procedure": {
            "runs": a.runs,
            "prompt_text": PROMPT,
            "screenshot_frames": list(SHOT_FRAMES),
            "ram_hash_range": [0, RAM_SIZE],
        },
        "consistent_across_runs": consistent,
        "baseline": runs[0],
    }
    if not consistent:
        doc["runs"] = runs
    with open(a.out, "w", encoding="utf-8", newline="\n") as f:
        json.dump(doc, f, ensure_ascii=False, indent=1)
        f.write("\n")
    print(json.dumps({"consistent": consistent, "prompt": runs[0]["prompt"],
                      "screens": runs[0]["screens_sha256"], "ram": runs[0]["ram_2mb_sha256"]}, indent=1))
    sys.exit(0 if consistent else 1)


if __name__ == "__main__":
    main()
