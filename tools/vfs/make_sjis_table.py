"""Write crates/xnr-kernel/src/sjis_table.rs: the Unicode of each character of
JIS X 0208, by row and cell, as Python's shift_jis codec maps them.

    python tools/vfs/make_sjis_table.py

The VFS names host files in Unicode and guest files in Shift_JIS (ADR-005).
"""
import os

OUT = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))),
                   "crates", "xnr-kernel", "src", "sjis_table.rs")

values = []
for row in range(1, 95):
    for cell in range(1, 95):
        try:
            char = bytes([0xA0 + row, 0xA0 + cell]).decode("euc_jp")
            values.append(ord(char) if len(char) == 1 and ord(char) < 0x10000 else 0)
        except UnicodeDecodeError:
            values.append(0)
lines = ["//! Written by tools/vfs/make_sjis_table.py. Do not edit.", "",
         "/// Unicode of JIS X 0208 row `r`, cell `c` at `(r - 1) * 94 + c - 1`, or 0.",
         f"pub static JIS_X_0208: [u16; {len(values)}] = ["]
for at in range(0, len(values), 12):
    lines.append("    " + " ".join(f"0x{value:04X}," for value in values[at:at + 12]))
lines.append("];")
with open(OUT, "w", encoding="ascii", newline="\n") as handle:
    handle.write("\n".join(lines) + "\n")
print(sum(1 for value in values if value), "characters")
