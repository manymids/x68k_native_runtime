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

- Linked via: `crates/xnr-cpu/Cargo.toml`
- Upstream: <https://github.com/benletchford/m68k-rs> (commit `540b6e070afa663d3d1e3094c433ff504e0537e8`, crate `m68k` 0.8.3)
- License: MIT, Copyright (c) 2026 Ben Letchford. The text is in
  [third_party/rust-licenses.txt](third_party/rust-licenses.txt) under `m68k`.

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
