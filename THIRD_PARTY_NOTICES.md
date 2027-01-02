# Third-Party Notices

This document lists third-party software and font assets included in or linked
into X68K Native Runtime (XNR), together with their copyright and license
notices. See also [third_party/manifest.toml](third_party/manifest.toml) for
full provenance records.

---

## 1. ymfm_oxide / ymfm (YM2151) — BSD-3-Clause

- Included in: `crates/ymfm-opm/`
- Upstream: <https://github.com/neetandev/neetan> (`crates/ymfm_oxide`, commit `078abd94022763fdee54ddc63547dc1724bbbd2d`), ported from Aaron Giles's `ymfm`

```text
Copyright (c) 2026 neetan developer team.
Copyright (c) 2021, Aaron Giles
All rights reserved.

Redistribution and use in source and binary forms, with or without modification,
are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software without
   specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL <COPYRIGHT HOLDER> BE LIABLE FOR ANY
DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

---

## 2. m68k-rs — MIT

- Included in: `third_party/m68k-rs/` (linked via `crates/xnr-cpu/Cargo.toml`)
- Upstream: <https://github.com/benletchford/m68k-rs> (commit `540b6e070afa663d3d1e3094c433ff504e0537e8`, crate `m68k` 0.8.3)
- License: MIT, Copyright (c) 2026 Ben Letchford. The text is in
  [third_party/m68k-rs/LICENSE](third_party/m68k-rs/LICENSE) and in
  [third_party/rust-licenses.txt](third_party/rust-licenses.txt) under `m68k`.
- XNR changed its 68060 paths. What changed, file by file, is in
  [third_party/m68k-rs/XNR-CHANGES.md](third_party/m68k-rs/XNR-CHANGES.md). The
  changed tree as a whole is under the GPL-3.0-or-later of XNR, because of the
  next item.

### 2.1 The 68060 extension of Musashi — GPL-2.0-or-later

- Derived into: `third_party/m68k-rs/src/core/fline_060.rs`, the FPU and the
  MMU of a 060turbo (`fpu060.rs`, `mmu060.rs`, `rmw060.rs`) and the 68060
  branches that XNR-CHANGES.md lists (which FPU words take which exception,
  RTE, the address error frame, CHK, CAS, the TTRs and TC.DWO of the MMU).
  These were written in Rust after comparing the two cores instruction by
  instruction; no C code of it is in XNR.
- Source: windows_x68k_mcp, a px68k-based emulator whose Musashi 4.60 was
  extended to the 68060 (`m68k060.h`, `m68k060_dispatch.inc`, `m68k060_mmu.c`,
  `fpu060_helper` and the 68060 branches of `m68kops.c` and `m68kcpu.h`). The
  extension states GPL-2.0-or-later at the top of its files and was written
  against Hatari's `newcpu_common.c` and `cpummu.c` (GPL-2.0-or-later) and the
  MC68060 User's Manual. No code of Hatari is in XNR. The author of the
  extension is the author of this repository. The px68k parts of
  windows_x68k_mcp are not used (see reports/license-audit.md).
- The tools in `tools/m68060/` build the extension as a test oracle on the
  developer's machine; it is not linked into XNR.

### 2.2 goose_sharp_x68000 — GPL-2.0-or-later

- Derived into: `third_party/m68k-rs/src/core/timing_um060.rs`,
  `third_party/m68k-rs/src/core/um060_cycles.bin`, the 060turbo FPU and MMU
  (`fpu060.rs`, `fx80.rs`, `mmu060.rs`, rewritten in Rust from
  `src/m60_fpu.goose`, `src/m40_softfloat.goose` and `src/m60_mmu.goose`), and
  the test tools in `tools/m68060/` (`oracle/`, `t_m60.py`, `t_m60_fpu.py`,
  `gen_m60_cycles.py`, `gen_rmw060.py`, `mc68060um_timing_notes.md`).
- Source: <https://github.com/manymids/goose_sharp_x68000> (`tools/m30`,
  `src/m60_ops.goose`, `src/m60_fpu.goose`, `src/m60_mmu.goose`,
  `src/m40_softfloat.goose`), by the author of this repository.
  The cycle counts themselves are the tables of the MC68060 User's Manual
  (M68060UM/AD Rev. 1, 1994), section 10.

### 2.3 SoftFloat Release 2a (derived parts, the 060turbo FPU only)

- Derived into: `third_party/m68k-rs/src/core/fx80.rs`, used only by the FPU
  of a 060turbo (`fpu060.rs`). No other model uses it: the 68881/68882/68040
  arithmetic of m68k-rs is unchanged.
- Its rounding (`round_pack`, `overflow`), the 68K NaN and the exception flags
  follow the `SOFTFLOAT_68K` code of the SoftFloat in `fpu060_helper`
  (QEMU / Hatari SoftFloat, derived from SoftFloat Release 2a by John R.
  Hauser, under GPL-2.0-or-later and the SoftFloat-2a terms), by way of
  goose_sharp_x68000's `src/m40_softfloat.goose`. Release 2b code is not
  included.
- As the SoftFloat-2a terms ask, the file says at its top that it is a
  derivative work and carries this notice:

  > This work is derived from the SoftFloat IEC/IEEE Floating-point Arithmetic
  > Package, Release 2a, written by John R. Hauser. THIS SOFTWARE IS
  > DISTRIBUTED AS IS, FOR FREE. Although reasonable effort has been made to
  > avoid it, THIS SOFTWARE MAY CONTAIN FAULTS THAT WILL AT TIMES RESULT IN
  > INCORRECT BEHAVIOR. USE OF THIS SOFTWARE IS RESTRICTED TO PERSONS AND
  > ORGANIZATIONS WHO CAN AND WILL TAKE FULL RESPONSIBILITY FOR ANY AND ALL
  > LOSSES, COSTS, OR OTHER PROBLEMS ARISING FROM ITS USE. Derivative works are
  > acceptable, even for commercial purposes, so long as (1) they include
  > prominent notice that the work is derivative, and (2) they include
  > prominent notice akin to these four paragraphs for those parts of this code
  > that are retained.

---

## 3. Rust Crates (Cargo dependencies)

The copyright notices and license texts of all crates are in
[third_party/rust-licenses.txt](third_party/rust-licenses.txt), which has to go
with a binary. Where a crate offers a choice, XNR takes the MIT license.

| Crate | License | Usage |
|---|---|---|
| `serde` / `serde_core` / `serde_json` | MIT OR Apache-2.0 | JSON / JSONL serialization |
| `itoa` | MIT OR Apache-2.0 | Transitive dependency of `serde_json` |
| `memchr` | Unlicense OR MIT | Transitive dependency of `serde_json` |
| `zmij` | MIT | Transitive dependency of `serde_json` |
| `sha2` | MIT OR Apache-2.0 | Digest verification |
| `block-buffer` / `cfg-if` / `cpufeatures` / `crypto-common` / `digest` / `typenum` | MIT OR Apache-2.0 | Transitive dependencies of `sha2` |
| `generic-array` | MIT | Transitive dependency of `sha2` |
| `libc` | MIT OR Apache-2.0 | Transitive dependency of `sha2` on aarch64 |
| `winapi-util` | Unlicense OR MIT | Host file identity / hard-link rejection on Windows (`xnr-kernel`) |
| `windows-sys` / `windows-link` | MIT OR Apache-2.0 | Transitive dependency of `winapi-util` on Windows |
| `proc-macro2` / `quote` / `serde_derive` / `syn` / `version_check` | MIT OR Apache-2.0 | Run while building only |
| `unicode-ident` | (MIT OR Apache-2.0) AND Unicode-3.0 | Runs while building only |

The Rust standard library (MIT OR Apache-2.0, with parts under other permissive
licenses) is in every binary too. Its notices come with the toolchain;
`tools/dist.py` puts them next to a binary as `third_party/rust-library.html`.

---

## 4. run68x — GPL-2.0-or-later

- Followed by: `crates/xnr-kernel/src/load.rs` (`load.c`) and `crates/xnr-kernel/src/memory.rs` (`dos_memory.c`), written in Rust for XNR in 2026
- Upstream: <https://github.com/kg68k/run68x> (commit `0ae44696d1c4dba60578c402a3293c2221352b7d`)
- XNR uses it under version 3 of the license or later, whose text is in [LICENSE](LICENSE).

```text
run68x - Human68k CUI Emulator based on run68
Copyright (C) 2025, 2026 TcbnErik

Contributors recorded in the original CVS history:
  masamic, yfujii

This program is free software; you can redistribute it and /or modify
it under the terms of the GNU General Public License as published by
the Free Software Foundation; either version 2 of the License, or
(at your option) any later version.
```

---

## 5. MicroPython — MIT

- Used as: `mpy-worker.exe`, a separate process. It is not in this repository; `tools/mpy/build.py` builds it.
- Upstream: <https://github.com/micropython/micropython> (tag `v1.24.1`). Parts of its `lib/` have other permissive licenses. Whoever distributes the binary has to add the notices of the parts that are in it.

```text
The MIT License (MIT)

Copyright (c) 2013-2024 Damien P. George

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

---

## 6. Libraries in the test programs

The X68000 programs in `tests/guest` and `tests/hle` have parts of elf2x68k,
newlib and libgcc in them. The notices are in
[tests/guest/LICENSES.txt](tests/guest/LICENSES.txt). They are only in the source
tree, not in `xnr` or the apps.

---

## 7. Compatibility Fonts

### Shinonome Gothic 16 — Public Domain
- Asset: `assets/fonts/compat16/glyphs.bin`
- Upstream: `shinonome-0.9.11p1` (<http://openlab.ring.gr.jp/efont/dist/shinonome/shinonome-0.9.11p1.tar.bz2>)
- Notice text: [assets/fonts/compat16/LICENSE.txt](assets/fonts/compat16/LICENSE.txt)

### KH Dot Hibiya 24 — SIL Open Font License 1.1
- Asset: `assets/fonts/compat24/glyphs.bin`
- Upstream: `khdotfont-20150527` (Copyright (c) Keitarou Hiraki, Font Silo. 1990-2015)
- License text: [assets/fonts/compat24/OFL.txt](assets/fonts/compat24/OFL.txt)
- Note: The OFL font asset remains under SIL OFL 1.1 as data and is separate from the GPL program text.

---

## 8. License and provenance audit

XNR itself is Copyright (C) 2026 manymids and licensed under `GPL-3.0-or-later`. See [LICENSE](LICENSE) for the
text, and [reports/license-audit.md](reports/license-audit.md) for where the
code comes from and what is still open before a release.
