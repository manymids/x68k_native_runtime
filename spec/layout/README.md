# spec/layout

ゲスト RAM 上の構造定義。仕様 MEM-003。各フィールドはオフセット、幅、対象版、確認状態、出典を持つ。

| ファイル | 内容 | 出典 |
|---|---|---|
| `oswork.yaml` | Human68k 3.02 OS ワーク（`$1C00` 以降） | run68x `human68k.h` |
| `memblk.yaml` | メモリブロックヘッダ（16 バイト） | run68x `human68k.h` |
| `psp.yaml` | PSP（256 バイト） | run68x `human68k.h` / `load.c` |
| `iocswork.yaml` | IOCS ワーク（`$800` 以降）の判明分 | markdown-memory `x68k_datacystal_ref` |
| `vectors.yaml` | 例外ベクタと DOS/IOCS コール表の位置 | markdown-memory `x68k_datacystal_ref`、run68x `human68k.h` |
| `cgrom.yaml` | CGROM の領域とフォント配置 | markdown-memory のメモリマップとフォント配置メモ |

幅が資料にないフィールドは `width: null`。`verified` は基準構成の RAM か cgrom.dat で確認済み（W0.4-c）。経緯は `reports/p0-layout.md`。
