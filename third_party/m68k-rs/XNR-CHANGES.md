# What XNR changed in m68k-rs

This tree is m68k-rs 0.8.3 at commit `540b6e070afa663d3d1e3094c433ff504e0537e8`
(<https://github.com/benletchford/m68k-rs>, MIT, Copyright (c) 2026 Ben
Letchford; the text is in [LICENSE](LICENSE)). The first commit that put it
here (`44888e0`) changed nothing in `src/`; it left out the tests, the benches
and the JIT's Cranelift dependencies. `git diff 44888e0 -- third_party/m68k-rs`
shows every change since.

Only the 68060 paths were changed, with one exception: the flags of CAS and
CAS2 on every model (below). Otherwise the 68000, 68EC030, 68030 and 68040 run
the same code as before, and `tools/m68060/t_same.py` checks that they give
the same results, cycles included.

The changes make the 68060 agree with the 68060 extension of Musashi 4.60 in
windows_x68k_mcp (by the author of XNR, GPL-2.0-or-later; checked there
against Hatari and the MC68060 User's Manual), and take its cycles from the
tables of the MC68060 User's Manual. The files that carry that work are under
the GPL-3.0-or-later of XNR:

| File | What |
|---|---|
| `src/core/fline_060.rs` (new) | FPU words on a 68060 without an FPU (or with PCR.DFP set): which take the FPU-disabled exception (vector 11, format 4), which are F-line and which illegal |
| `src/core/timing_um060.rs`, `src/core/um060_cycles.bin` (new) | cycles from MC68060UM section 10, as goose_sharp_x68000 counts them; the table is written by `tools/m68060/gen_m60_cycles.py` |
| `src/core/decode.rs` | F000-F039 illegal; cpSAVE/cpRESTORE privileged only for coprocessor 1; STOP in the user state; RTE of formats 0, 1, 2, 3, 4 and the format error |
| `src/core/exceptions.rs` | the address error frame (format $A, written through the MMU), the FSLW for a transparent translation register, the exception cycles |
| `src/core/cpu.rs`, `ea.rs`, `execute.rs`, `trace_jit.rs` | the M bit stays with S clear; the MMU is looked at when a TTR or TC.DWO is on with translation off; state for the cycle count |
| `src/core/instructions/integer_arith.rs` | CHK sets only N |
| `src/core/instructions/compare_swap.rs` | 68060: CAS reads first, then the misaligned trap. All models: the flags of CAS and CAS2 are those of destination minus Dc (M68000PRM, as Musashi; upstream had Dc minus destination) |
| `src/fpu/operations.rs` | FPCR and FPSR keep only the bits of the 68060 |
| `src/mmu/mod.rs`, `translation.rs`, `ttr.rs` | TTR matching of the 68060 (S field, W bit) and TC.DWO with translation off |
| `src/core/fpu060.rs` (new) | the FPU of a 060turbo: which instructions and data it takes, its exceptions and their frames (the vector read first, a fault there halts), FSAVE/FRESTORE, the pending FP exceptions. What the FPSP would emulate goes to the FPU of m68k-rs when `emulate_unimplemented_060` is set (as XNR runs) |
| `src/core/fx80.rs` (new) | the 80-bit arithmetic of that FPU, from SoftFloat-2a's 68K code (see the notice at its top and THIRD_PARTY_NOTICES.md 2.3). Used by no other model |
| `src/core/mmu060.rs` (new), `src/core/rmw060.rs` (new) | the MMU of a 060turbo: every read and write of a 060turbo goes through it (table walk, ATC of 16 sets x 4 ways, the FSLW with the RMW bits of each instruction, the format 4 access error that restarts the instruction). `rmw060.rs` is written by `tools/m68060/gen_rmw060.py` |
| `src/core/cpu.rs`, `ea.rs`, `execute.rs`, `exceptions.rs`, `decode.rs`, `instructions/bitfield.rs`, `instructions/move16.rs` | the 060turbo hooks: reads, writes and fetches to `mmu060.rs`; the trace, the interrupt and the FPU read the vector before their frame; a write to TC empties the ATC; PFLUSH and PLPA; memory indirect pointers read plain; bitfields of three bytes as a word and a byte; MOVE16 as one line each way; BSR pushes before it branches. On every 68060: an exception that the instruction took cancels its trace (Musashi060) |

What is left different from Musashi060 on purpose, and why, is in
[tools/m68060/README.md](../../tools/m68060/README.md).
