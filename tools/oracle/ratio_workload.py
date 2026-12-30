"""One Musashi region-count session for W0.5-e.

Boots a copy of a disk from a fresh system directory. The region file is written
when the oracle exits, into the session directory, and copied to --out.
"""
import argparse
import json
import os
import shutil
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Mcp  # noqa: E402
from regbase import PROMPT, RTC_EPOCH, ROOT  # noqa: E402

DEFAULT_EXE = os.path.join(ROOT, ".oracle", "arcl-build-musashi", "arcl_windows_x68k.exe")
IPL = os.path.join(ROOT, "keropi", "IPLROMXV.DAT")
CG = os.path.join(ROOT, "keropi", "cgrom.dat")


def parse_region(text):
    out = {"regions": {}}
    for line in text.splitlines():
        parts = line.split()
        if not parts:
            continue
        if parts[0] == "self_check":
            out["self_check"] = parts[1]
        elif parts[0] in ("total_instr", "total_cycles", "sum_instr", "sum_cycles",
                          "stack_overflow", "stack_underflow"):
            out[parts[0]] = int(parts[1])
        elif parts[0] == "stack_hwm":
            out["stack_hwm"] = int(parts[1])
        elif parts[0] == "guest_floor":
            out["guest_floor"] = parts[1]
        elif parts[0] in ("guest", "dos", "fe", "iocs", "other") and len(parts) == 3:
            out["regions"][parts[0]] = {"instr": int(parts[1]), "cycles": int(parts[2])}
        elif parts[0] == "host_self_check":
            out["host_self_check"] = parts[1]
        elif parts[0] == "host_total":
            out["host_total"] = int(parts[1])
        elif parts[0].startswith("host_") and len(parts) == 2:
            out.setdefault("host", {})[parts[0][5:]] = int(parts[1])
    return out


def run_session(exe, disk, steps, out_dir):
    os.makedirs(out_dir, exist_ok=True)
    parent = os.environ.get("TMP") or os.environ.get("TEMP") or None
    work = tempfile.mkdtemp(prefix="xnrratio_", dir=parent)
    log = []
    try:
        keropi = os.path.join(work, "sys", "keropi")
        os.makedirs(keropi)
        shutil.copyfile(IPL, os.path.join(keropi, "iplrom.dat"))
        shutil.copyfile(CG, os.path.join(keropi, "cgrom.dat"))
        disk_copy = os.path.join(work, os.path.basename(disk))
        shutil.copyfile(disk, disk_copy)
        cmd = [exe, "--mcp", "--no-window", "--mcp-layers", "all",
               "--system-dir", os.path.join(work, "sys"), disk_copy]
        env_note = {
            "PX68K_FORCE_MUSASHI": os.environ.get("PX68K_FORCE_MUSASHI"),
            "PX68K_REGION_COUNT": os.environ.get("PX68K_REGION_COUNT"),
            "PX68K_RTC_EPOCH": os.environ.get("PX68K_RTC_EPOCH"),
        }
        mcp = Mcp(cmd, cwd=work)
        try:
            mcp.initialize()
            for step in steps:
                op = step["op"]
                if op == "run":
                    args = {"frames": step["frames"]}
                    if step.get("text_match"):
                        args["text_match"] = step["text_match"]
                    payload, err = mcp.tool("arcl_run", args)
                    log.append({"op": "run", "args": args, "error": err, "payload": payload})
                elif op == "command":
                    payload, err = mcp.tool("arcl_command", {"command": step["command"]})
                    log.append({"op": "command", "command": step["command"], "error": err,
                                "payload": payload})
                elif op == "mark":
                    mark = os.path.join(work, "px68k_host_mark")
                    snap = os.path.join(work, "px68k_host_snap.txt")
                    if os.path.exists(snap):
                        os.remove(snap)
                    with open(mark, "w", encoding="ascii") as f:
                        f.write("1\n")
                    deadline = time.time() + 3
                    while time.time() < deadline and not os.path.isfile(snap):
                        time.sleep(0.01)
                    log.append({"op": "mark", "snap": os.path.isfile(snap)})
                elif op == "joy":
                    payload, err = mcp.tool("arcl_joypad", {
                        "button": step["button"], "action": "tap",
                        "frames": step.get("frames", 8)})
                    log.append({"op": "joy", "button": step["button"], "error": err,
                                "payload": payload})
                elif op == "shot":
                    payload, err = mcp.tool("arcl_screenshot",
                                            {"path": step["path"], "inline": False})
                    log.append({"op": "shot", "path": step["path"], "error": err})
                else:
                    raise RuntimeError(f"unknown step {op}")
            console, err = mcp.tool("arcl_console_read")
            log.append({"op": "console", "error": err,
                        "text": (console.get("text") or "")[-1500:]})
        finally:
            mcp.close()
        region_path = os.path.join(work, "px68k_region.txt")
        if not os.path.isfile(region_path):
            raise RuntimeError("px68k_region.txt was not written\n" + "\n".join(mcp.stderr[-20:]))
        shutil.copyfile(region_path, os.path.join(out_dir, "px68k_region.txt"))
        with open(region_path, encoding="ascii") as f:
            region = parse_region(f.read())
        snap_path = os.path.join(work, "px68k_host_snap.txt")
        snap = None
        if os.path.isfile(snap_path):
            shutil.copyfile(snap_path, os.path.join(out_dir, "px68k_host_snap.txt"))
            with open(snap_path, encoding="ascii") as f:
                snap = parse_region(f.read())
        result = {"disk": os.path.basename(disk), "env": env_note, "steps": log,
                  "region": region, "snap": snap}
        with open(os.path.join(out_dir, "session.json"), "w", encoding="utf-8", newline="\n") as f:
            json.dump(result, f, ensure_ascii=False, indent=1)
            f.write("\n")
        return result
    finally:
        shutil.rmtree(work, ignore_errors=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--disk", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--exe", default=DEFAULT_EXE)
    ap.add_argument("--scenario", choices=("boot", "tree", "frames", "play"), required=True)
    ap.add_argument("--frames", type=int, default=2400)
    ap.add_argument("--after", type=int, default=600)
    ap.add_argument("--button", default="b")
    ap.add_argument("--shot")
    a = ap.parse_args()
    os.environ["PX68K_RTC_EPOCH"] = RTC_EPOCH
    if a.scenario == "boot":
        steps = [{"op": "run", "frames": 3000, "text_match": PROMPT}]
    elif a.scenario == "tree":
        steps = [{"op": "run", "frames": 3000, "text_match": PROMPT},
                 {"op": "command", "command": "TREE"}]
    elif a.scenario == "play":
        steps = [{"op": "run", "frames": a.frames},
                 {"op": "joy", "button": a.button, "frames": 8},
                 {"op": "run", "frames": a.after}]
        if a.shot:
            steps.append({"op": "shot", "path": os.path.abspath(a.shot)})
    else:
        steps = [{"op": "run", "frames": a.frames}]
        if a.shot:
            steps.append({"op": "shot", "path": os.path.abspath(a.shot)})
    result = run_session(a.exe, os.path.abspath(a.disk), steps, os.path.abspath(a.out))
    region = result["region"]
    print(json.dumps({
        "self_check": region.get("self_check"),
        "total_instr": region.get("total_instr"),
        "total_cycles": region.get("total_cycles"),
        "regions": region.get("regions"),
        "guest_floor": region.get("guest_floor"),
        "last_step_error": result["steps"][-1].get("error"),
    }, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
