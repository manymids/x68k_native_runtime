"""Generate spec/api/{dos,iocs,fe}.yaml (W0.4-a, spec 5.3).

Sources (puni documents and their copies/translations are not used):
  A02 run68x  - which calls are implemented (doscall.c / iocscall.c / line_f.c)
  A04 v68     - call-name tables and implemented calls (v68doscall.c / v68iocscall.c / v68fecall.c)
  m0_snapshot - DOS ($1800) and IOCS ($400) vector tables in the T-REG-001 RAM dump of the
                primary oracle right after the first A> prompt

Only the minimum fields are filled; anything not established is null.
"""
import argparse
import collections
import hashlib
import json
import os
import re
import struct
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SRC = os.path.join(ROOT, ".oracle", "src")
RUN68X = os.path.join(SRC, "run68x")
V68 = os.path.join(SRC, "v68")
RAM_DUMP = os.path.join(ROOT, "reports", "raw", "regbase", "run1_ram.bin")
BASELINE = os.path.join(ROOT, "reports", "p0-oracle-baseline.json")
OUT_DIR = os.path.join(ROOT, "spec", "api")

PROFILE = "base_xvi_iplrom11_human302"
DOS_TABLE = 0x1800
IOCS_TABLE = 0x400

# Calls exercised by tests/hle/thle1.s, whose M0/run68x outputs matched (reports/p0-hle-port-units.md).
PROBED = {
    "DOS": {0x00, 0x02, 0x09, 0x30, 0x3D, 0x48, 0x49},
    "IOCS": {0x21},
    "FE": {0x00, 0x01, 0x11},
}

# Observed on M0 by tests/hle/thle2.s (reports/p0-api-ledger.md).
M0_PROBES = {
    ("DOS", 0x14): (False, "returns d0=-1"),
    ("DOS", 0x51): (True, "same d0 as $FF81"),
    ("DOS", 0x81): (True, "same d0 as $FF51"),
    ("DOS", 0xF5): (True, "returns d0=$00001C08"),
    ("IOCS", 0xE0): (False, "Human68k error dialog 'エラー($01E0)' waits for abort/retry/ignore"),
}

# Human68k dispatches $FFF0-$FFFF without the $1800 table ($FFF5 works although its slot holds the
# undefined handler), so the table says nothing about this range.
DOS_TABLE_BLIND = range(0xF0, 0x100)


def read(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read()


def git_head(path):
    head = read(os.path.join(path, ".git", "HEAD")).strip()
    if head.startswith("ref: "):
        ref = head[5:]
        loose = os.path.join(path, ".git", *ref.split("/"))
        if os.path.exists(loose):
            return read(loose).strip()
        for line in read(os.path.join(path, ".git", "packed-refs")).splitlines():
            if line.endswith(" " + ref):
                return line.split()[0]
    return head


def function_body(src, signature):
    start = src.index(signature)
    depth, i = 0, src.index("{", start)
    for j in range(i, len(src)):
        if src[j] == "{":
            depth += 1
        elif src[j] == "}":
            depth -= 1
            if depth == 0:
                return src[i:j + 1]
    raise ValueError(signature)


def top_level_cases(body, indent):
    return {int(m, 16) for m in re.findall(rf"^ {{{indent}}}case 0x([0-9A-Fa-f]+):", body, re.M)}


def run68x_implemented():
    dos = top_level_cases(function_body(read(os.path.join(RUN68X, "src", "doscall.c")), "bool dos_call(UByte code)"), 4)
    # dos_call folds $80-$AF onto $50-$7F before dispatching.
    dos |= {c + 0x30 for c in dos if 0x50 <= c <= 0x7F}
    iocs = top_level_cases(function_body(read(os.path.join(RUN68X, "src", "iocscall.c")), "bool iocs_call()"), 4)
    fe = top_level_cases(function_body(read(os.path.join(RUN68X, "src", "line_f.c")), "static bool fefunc(UByte code)"), 4)
    return {"DOS": dos, "IOCS": iocs, "FE": fe}


def v68_tables():
    names, impl = {}, {}
    for family, fname, table, prefix, func in (
            ("DOS", "v68doscall.c", "dos_call_names", "DOS_CALL_", "int v68_dos_call(uint16_t instr)"),
            ("IOCS", "v68iocscall.c", "iocs_call_names", "IOCS_CALL_", "int v68_iocs_call(uint16_t instr)"),
            ("FE", "v68fecall.c", "fe_call_names", "FE_CALL_", "int v68_fe_call(uint16_t instr)")):
        src = read(os.path.join(V68, fname))
        start = src.index(table + "[")
        body = src[start:src.index("};", start)]
        tab = {}
        for code, name in re.findall(r'/\*\s*(?:0x)?([0-9a-fA-F]{2,4})\s*\*/\s*"([^"]*)"', body):
            if name and name != "?":
                sym = name if name.startswith("_") else "_" + name
                tab[int(code, 16) & 0xFF] = sym
        names[family] = tab
        defines = {k: int(v, 16) for k, v in re.findall(rf"#define\s+{prefix}(\w+)\s+0x([0-9a-fA-F]+)", src)}
        cases = re.findall(rf"case\s+{prefix}(\w+)\s*:", function_body(src, func))
        impl[family] = {defines[c] & 0xFF for c in cases if c in defines}
    return names, impl


def m0_tables(ram):
    out = {}
    for family, base in (("DOS", DOS_TABLE), ("IOCS", IOCS_TABLE)):
        # The 68000 drives only A1-A23; ROM fills unused IOCS slots with (call << 24) | handler.
        vec = tuple(v & 0xFFFFFF for v in struct.unpack(">256I", ram[base:base + 1024]))
        undefined_handler, count = collections.Counter(vec).most_common(1)[0]
        out[family] = {"vectors": vec, "undefined_handler": undefined_handler, "undefined_count": count}
    return out


def yaml_scalar(v):
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, int):
        return str(v)
    if isinstance(v, list):
        return "[" + ", ".join(yaml_scalar(x) for x in v) + "]"
    s = str(v)
    if re.fullmatch(r"[A-Za-z0-9_.$+/-]+", s) and s not in ("null", "true", "false", "yes", "no"):
        return s
    return json.dumps(s, ensure_ascii=False)


def build(family, opbase, run68x, v68_names, v68_impl, m0):
    entries = []
    for code in range(256):
        sym = v68_names[family].get(code)
        in_run68x = code in run68x[family]
        in_v68 = code in v68_impl[family]
        m0_vec = m0_defined = alias_of = None
        if family in m0:
            vectors = m0[family]["vectors"]
            m0_vec = vectors[code]
            m0_defined = m0_vec != m0[family]["undefined_handler"]
            # Human68k 3.02 keeps $FF50-$FF7F as aliases of $FF80-$FFAF; confirmed per entry by equal vectors.
            if family == "DOS" and 0x50 <= code <= 0x7F and m0_defined and m0_vec == vectors[code + 0x30]:
                alias_of = f"0x{opbase | (code + 0x30):04x}"
                sym = sym or v68_names[family].get(code + 0x30)
            if family == "DOS" and code in DOS_TABLE_BLIND:
                m0_defined = None
        probe = M0_PROBES.get((family, code))
        if probe:
            m0_defined = probe[0]
        if not (sym or in_run68x or in_v68 or m0_defined or probe):
            continue
        sources = []
        if in_run68x:
            sources.append("A02")
        if sym or in_v68:
            sources.append("A04")
        if m0_vec is not None and not (family == "DOS" and code in DOS_TABLE_BLIND):
            sources.append("m0_snapshot")
        if probe:
            sources.append("m0_probe")
        ported = []
        if in_run68x:
            ported.append("run68x")
        if in_v68:
            ported.append("v68")
        entries.append({
            "family": family,
            "symbol": sym,
            "opcode": f"0x{opbase | code:04x}" if family != "IOCS" else f"0x{code:02x}",
            "profile": PROFILE,
            "status": "specified_unverified" if (in_run68x or in_v68) else "discovered",
            "entry": "trap15" if family == "IOCS" else "f_line",
            "sources": sources,
            "tests": (["thle1"] if code in PROBED[family] else []) + (["thle2"] if probe else []),
            "m0_defined": m0_defined,
            "m0_probe": probe[1] if probe else None,
            "m0_vector": None if m0_vec is None else f"0x{m0_vec:06x}",
            "implemented_in": ported,
            "alias_of": alias_of,
        })
    return entries


def write_yaml(path, header, entries):
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        for line in header:
            f.write(f"# {line}\n" if line else "#\n")
        for e in entries:
            first = True
            for k, v in e.items():
                f.write(("- " if first else "  ") + f"{k}: {yaml_scalar(v)}\n")
                first = False


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ram", default=RAM_DUMP)
    ap.add_argument("--out", default=OUT_DIR)
    a = ap.parse_args()

    with open(a.ram, "rb") as f:
        ram = f.read()
    ram_sha = hashlib.sha256(ram).hexdigest()
    with open(BASELINE, encoding="utf-8") as f:
        expected = json.load(f)["baseline"]["ram_2mb_sha256"]
    if ram_sha != expected:
        sys.exit(f"RAM dump {ram_sha} does not match T-REG-001 baseline {expected}")

    run68x = run68x_implemented()
    v68_names, v68_impl = v68_tables()
    m0 = m0_tables(ram)
    summary = {}
    for family, fname, opbase in (("DOS", "dos.yaml", 0xFF00), ("IOCS", "iocs.yaml", 0), ("FE", "fe.yaml", 0xFE00)):
        entries = build(family, opbase, run68x, v68_names, v68_impl, m0)
        header = [
            f"spec/api/{fname} - generated by tools/api_ledger/gen_ledger.py; do not edit by hand.",
            f"profile {PROFILE}: X68000 XVI class, 68000 10MHz, 2MB, IPLROM 1.1, Human68k 3.02 (reports/p0-inventory.md 4).",
            "sources:",
            f"  A02 run68x {git_head(RUN68X)} (GPL-2.0-or-later): implemented calls",
            f"  A04 v68 {git_head(V68)} (GPL-3.0): call names, implemented calls",
            f"  m0_snapshot: T-REG-001 RAM dump sha256 {ram_sha}",
        ]
        if family in m0:
            t = m0[family]
            base = DOS_TABLE if family == "DOS" else IOCS_TABLE
            header += [
                f"m0_defined: vector table at ${base:x}; entries equal to the most common target "
                f"(${t['undefined_handler']:x}, {t['undefined_count']} entries) are taken as the undefined-call handler.",
                "  This is an inference from the snapshot; entries with m0_probe were confirmed by calling them.",
            ]
            if family == "DOS":
                header.append("  $FFF0-$FFFF bypass the table on M0 ($FFF5 works), so m0_defined is null there unless probed.")
        header += [
            "status: specified_unverified = implemented in run68x or v68; discovered = named or defined only.",
            "        Neither means the behaviour matches M0; differential tests decide that.",
            "tests: thle1 = tests/hle/thle1.s (run68x output matched M0); thle2 = tests/hle/thle2.s (M0 probe).",
            "m0_probe: what the call did on M0 when called by thle2.",
            "symbol null = no name in the sources used.",
            "alias_of: DOS $FF50-$FF7F whose M0 vector equals that of the call $30 higher; the name is taken from it.",
            "m0_vector: low 24 bits of the table entry (the 68000 address bus).",
        ]
        write_yaml(os.path.join(a.out, fname), header, entries)
        summary[family] = {
            "entries": len(entries),
            "specified_unverified": sum(e["status"] == "specified_unverified" for e in entries),
            "discovered": sum(e["status"] == "discovered" for e in entries),
            "m0_defined": sum(bool(e["m0_defined"]) for e in entries),
            "m0_defined_without_name": sum(bool(e["m0_defined"]) and not e["symbol"] for e in entries),
            "named_but_m0_undefined": sum(e["m0_defined"] is False and bool(e["symbol"]) for e in entries),
        }
    print(json.dumps(summary, indent=1))


if __name__ == "__main__":
    main()
