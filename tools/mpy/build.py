#!/usr/bin/env python3
"""Build a restricted Windows MicroPython binary (`target/mpy/mpy-worker.exe`)
from upstream MicroPython v1.24.1 (MIT) for the XNR HLE Service Platform.

Compile-time removals:
  - MICROPY_PY_OS = 0 (removes `os` / `os.system` / `os.getenv`)
  - MICROPY_PY_UCTYPES = 0 (removes raw pointer memory access)
  - MICROPY_PY_MACHINE = 0 (removes `machine.mem8/16/32`)
  - `socket` is absent on the Windows port by default

Combined with `tools/mpy/worker_runner.py`, macros only have access to safe
pure-computation builtins and the `xnr_service` JSON-RPC bridge.
"""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MPY_DIR = ROOT / "target" / "mpy"
SRC_DIR = MPY_DIR / "src"
OUT_EXE = MPY_DIR / "mpy-worker.exe"
MPY_TAG = "v1.24.1"
MPY_REPO = "https://github.com/micropython/micropython.git"

SANDBOX_OVERRIDES = {
    "MICROPY_PY_OS": "(0)",
    "MICROPY_PY_OS_SYSTEM": "(0)",
    "MICROPY_PY_OS_GETENV_PUTENV_UNSETENV": "(0)",
    "MICROPY_PY_UCTYPES": "(0)",
    "MICROPY_PY_MACHINE": "(0)",
}


def find_msbuild() -> Path:
    vswhere = Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / (
        r"Microsoft Visual Studio\Installer\vswhere.exe"
    )
    if vswhere.is_file():
        res = subprocess.run(
            [str(vswhere), "-latest", "-property", "installationPath"],
            capture_output=True,
            text=True,
            check=False,
        )
        vs_path = res.stdout.strip()
        if vs_path:
            candidate = Path(vs_path) / "MSBuild" / "Current" / "Bin" / "MSBuild.exe"
            if candidate.is_file():
                return candidate
    found = shutil.which("MSBuild.exe") or shutil.which("msbuild")
    if found:
        return Path(found)
    raise RuntimeError("MSBuild.exe not found (install Visual Studio C++ build tools)")


def ensure_source() -> None:
    MPY_DIR.mkdir(parents=True, exist_ok=True)
    if not (SRC_DIR / ".git").exists():
        print(f">> cloning MicroPython {MPY_TAG} into {SRC_DIR}")
        subprocess.run(
            ["git", "clone", "--depth", "1", "--branch", MPY_TAG, MPY_REPO, str(SRC_DIR)],
            check=True,
        )


def patch_mpconfig() -> None:
    cfg = SRC_DIR / "ports" / "windows" / "mpconfigport.h"
    text = cfg.read_text(encoding="utf-8")
    updated = text
    for macro, val in SANDBOX_OVERRIDES.items():
        pattern = re.compile(rf"^(\s*#define\s+{re.escape(macro)}\s+)\([^)]*\)", re.M)
        updated, count = pattern.subn(rf"\g<1>{val}", updated)
        if count == 0:
            raise RuntimeError(f"failed to patch {macro} in {cfg}")
    if updated != text:
        cfg.write_text(updated, encoding="utf-8")
        print(">> patched ports/windows/mpconfigport.h for XNR sandbox profile")
        # Clear cached genhdr so moduledefs.h regenerates without removed modules.
        genhdr = SRC_DIR / "ports" / "windows" / "build-standard" / "genhdr"
        if genhdr.exists():
            shutil.rmtree(genhdr)

    # Strip frozen network/fs packages (ssl, mip, etc.) and freeze a single
    # marker module so MSVC does not reject an empty frozen_content.c array.
    variants_dir = SRC_DIR / "ports" / "windows" / "variants"
    marker = variants_dir / "xnr_sandbox_info.py"
    marker.write_text('SANDBOX_PROFILE = "xnr-mpy-v1"\n', encoding="utf-8")
    manifest = variants_dir / "manifest.py"
    minimal_manifest = 'module("xnr_sandbox_info.py", base_path="$(PORT_DIR)/variants")\n'
    if manifest.is_file() and manifest.read_text(encoding="utf-8") != minimal_manifest:
        manifest.write_text(minimal_manifest, encoding="utf-8")
        print(">> patched ports/windows/variants/manifest.py for XNR sandbox profile")


def build() -> None:
    ensure_source()
    patch_mpconfig()
    msbuild = find_msbuild()

    env = os.environ.copy()
    # _CL_ is appended after project flags so /utf-8 and /WX- override /WX on CP932 Windows.
    env["_CL_"] = "/utf-8 /WX-"
    py_exe = shutil.which("py") or sys.executable

    for proj in [
        SRC_DIR / "mpy-cross" / "mpy-cross.vcxproj",
        SRC_DIR / "ports" / "windows" / "micropython.vcxproj",
    ]:
        print(f">> building {proj.name}")
        subprocess.run(
            [
                str(msbuild),
                str(proj),
                "/p:Configuration=Release",
                "/p:Platform=x64",
                f"/p:PyPython={py_exe}",
                "/m",
                "/v:minimal",
            ],
            env=env,
            check=True,
        )

    built = SRC_DIR / "ports" / "windows" / "build-standard" / "micropython.exe"
    if not built.is_file():
        candidates = list((SRC_DIR / "ports" / "windows").rglob("micropython.exe"))
        if not candidates:
            raise RuntimeError("micropython.exe was not produced")
        built = candidates[0]

    shutil.copy2(built, OUT_EXE)
    print(f">> installed {OUT_EXE} ({OUT_EXE.stat().st_size} bytes)")


def smoke_test() -> None:
    # Verify dangerous modules were removed at compile time.
    for mod in ("os", "socket", "uctypes", "machine", "ffi"):
        res = subprocess.run(
            [str(OUT_EXE), "-c", f"import {mod}"],
            capture_output=True,
            text=True,
            check=False,
        )
        if res.returncode == 0:
            raise RuntimeError(f"security check failed: `{mod}` is still importable")
    res = subprocess.run(
        [str(OUT_EXE), "-c", "import json; print(json.dumps({'ok': 1 + 2}))"],
        capture_output=True,
        text=True,
        check=True,
    )
    if '"ok": 3' not in res.stdout and '"ok":3' not in res.stdout:
        raise RuntimeError(f"unexpected MicroPython output: {res.stdout!r}")
    print(">> mpy-worker smoke test passed (os/socket/uctypes/machine/ffi absent, json ok)")


if __name__ == "__main__":
    build()
    smoke_test()
