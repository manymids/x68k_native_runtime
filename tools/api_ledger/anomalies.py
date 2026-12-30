"""List ledger entries where the source names and the M0 vector tables disagree."""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def entries(path):
    cur, out = None, []
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#"):
                continue
            m = re.match(r"(- |  )(\w+): (.*)", line.rstrip("\n"))
            if not m:
                continue
            if m.group(1) == "- ":
                cur = {}
                out.append(cur)
            cur[m.group(2)] = m.group(3)
    return out


for fam in sys.argv[1:] or ["dos", "iocs"]:
    es = entries(os.path.join(ROOT, "spec", "api", f"{fam}.yaml"))
    named_undef = [(e["opcode"], e["symbol"], e["implemented_in"]) for e in es
                   if e["m0_defined"] == "false" and e["symbol"] != "null"]
    def_noname = [(e["opcode"], e["m0_vector"]) for e in es
                  if e["m0_defined"] == "true" and e["symbol"] == "null"]
    print(f"== {fam}: named but M0 undefined ({len(named_undef)})")
    for x in named_undef:
        print("  ", *x)
    print(f"== {fam}: M0 defined without name ({len(def_noname)})")
    print("  ", " ".join(f"{o}->{v}" for o, v in def_noname))
