#!/usr/bin/env python3
"""gen_rmw060.py OPMAP60: third_party/m68k-rs/src/core/rmw060.rs を作る。

060turbo の MMU で、読んで書き戻す命令 (Musashi060 の m68ki_rmw_read/write と m68ki_lrmw_read/write を
使う処理) を、照合プログラム (68060 の Musashi060) の命令の名前 (opmap60.txt) から決める。goose_sharp_x68000 の
tools/m30/gen_m60_tables.py の rmw60 と同じ分け方。
1: 読み書きとも RMW、2: ロックした RMW (TAS、CAS、CAS2)、3: 最初の読み込み (元の値) だけ普通で、残りが RMW。
"""
import sys

MEM_EA = ('_ai', '_pi', '_pd', '_di', '_ix', '_aw', '_al', '_pi7', '_pd7')


def rmw60(n):
    f = n.split('_')[0]
    mem = n.endswith(MEM_EA)
    if f in ('abcd', 'sbcd', 'addx', 'subx'):
        return 3 if '_mm' in n else 0
    if f in ('add', 'and', 'or', 'sub') and '_re_' in n:
        return 1
    if f in ('eor', 'addi', 'andi', 'ori', 'subi', 'eori', 'addq', 'subq', 'neg', 'negx', 'not', 'nbcd') and mem:
        return 1
    if f in ('asl', 'asr', 'lsl', 'lsr', 'rol', 'ror', 'roxl', 'roxr') and mem:
        return 1
    if f in ('bchg', 'bclr', 'bset') and mem:
        return 1
    if f == 'cas2' or (f in ('cas', 'tas') and mem):
        return 2
    return 0


def main():
    names = [l.split()[1] for l in open(sys.argv[1])]
    assert len(names) == 65536
    runs = []
    for i in range(65536):
        k = rmw60(names[i])
        if k == 0:
            continue
        if runs and runs[-1][0] + runs[-1][1] == i and runs[-1][2] == k:
            runs[-1][1] += 1
        else:
            runs.append([i, 1, k])
    out = [
        "//! XNR: the 68060 instructions that read and write back on a 060turbo's",
        "//! MMU (FSLW RW and LK), by opcode. Made by tools/m68060/gen_rmw060.py from",
        "//! the handler names of Musashi060 (windows_x68k_mcp); do not edit by hand.",
        "//!",
        "//! Runs of (first opcode, count, kind): 1 RMW, 2 locked RMW (TAS, CAS, CAS2),",
        "//! 3 the first read plain and the rest RMW (ABCD, ADDX, ... -(Ay),-(Ax)).",
        "",
        "pub(crate) const RMW060_RUNS: [(u16, u16, u8); %d] = [" % len(runs),
    ]
    for a, b, c in runs:
        out.append("    (0x%04X, %d, %d)," % (a, b, c))
    out.append("];")
    open('third_party/m68k-rs/src/core/rmw060.rs', 'w').write('\n'.join(out) + '\n')


main()
