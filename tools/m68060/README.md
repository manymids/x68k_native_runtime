# 68060 の照合（tools/m68060）

XNR の `--cpu 68060`（MC68EC060、FPU と MMU なし）と `--cpu 060turbo`（FPU と MMU あり）を、
windows_x68k_mcp の Musashi 4.60 の 68060 拡張（このリポジトリの作者のもの。以下 Musashi060）と
1 命令ずつ比べる道具です。やり方は goose_sharp_x68000 の `tools/m30` と同じで、そこから持ってきました。

## ファイル

| ファイル | 中身 |
|---|---|
| `oracle/build60.sh` | windows_x68k_mcp の Musashi060 から照合用の実行ファイル（`m60`、`m60f`、`m40`、`m30`）と、命令ワードごとの処理の名前（`opmap60.txt` など）を作る |
| `oracle/harness.c`、`dump*.c` | 照合用の実行ファイルの本体と表の書き出し |
| `harness/` | XNR の m68k-rs（`third_party/m68k-rs`）で同じ入力を 1 命令動かす Rust の実行ファイル。XNR のワークスペースの外にある |
| `t_m60.py` | 乱数で 1 命令の試験を作って両方に流し、違いを処理の名前ごとに数える。既知の違い（下）は分けて数える |
| `t_m60_fpu.py` | FPU の命令だけの試験（060turbo） |
| `t_same.py` | 同じ試験を m68k-rs の変更前と変更後に流し、68030 と 68040 の結果が 1 行も変わらないことを確かめる（CAS と CAS2 のフラグを直したあとは、その 2 命令の分だけ変わる） |
| `t_cas.py` | CAS と CAS2 だけの試験を Musashi と m68k-rs の 2 つの版に流し、サイクル数を除いて合わない数を比べる |
| `gen_m60_cycles.py`、`mc68060um_timing_notes.md` | MC68060 User's Manual 10 章の表から命令ワードごとのサイクル数を作る（`third_party/m68k-rs/src/core/um060_cycles.bin`）。表の書き写しもある |

## 使い方

```sh
MCP=/path/to/windows_x68k_mcp sh tools/m68060/oracle/build60.sh /tmp/oracle60
(cd tools/m68060/harness && cargo build --release)
ORACLE=/tmp/oracle60/m60 OPMAP=/tmp/oracle60/opmap60.txt M60=1 python3 tools/m68060/t_m60.py 30000 1
ORACLE=/tmp/oracle60/m60f OPMAP=/tmp/oracle60/opmap60.txt M60F=1 MMU=0 python3 tools/m68060/t_m60.py 20000 1
ORACLE=/tmp/oracle60/m60f OPMAP=/tmp/oracle60/opmap60.txt M60F=1 python3 tools/m68060/t_m60_fpu.py 2000 1
```

`MMU`、`IRQ`、`FAULT`、`ODD`、`TRACE`、`MODE=rte` で試験の作り方を変えられます。`V=1` は違いの例を、
`OPS=1` は違った命令ワードを出します。`t_same.py OLD NEW N` は 2 つの harness を比べます。
Musashi060 のソースはこのリポジトリに入れていません。照合用の実行ファイルは手元で作るもので、XNR には
リンクしません。

## 結果（2027-01-02）

| 試験 | 件数 | 説明のつかない違い |
|---|---|---|
| 68060（FPU・MMU なし）、種 7 と 8 | 各 30,000 | 4 件と 0 件 |
| 68060、RTE の形式 | 10,000 | 0 件 |
| 060turbo、MMU なし | 20,000 | 54 件（FPIAR 26、MMU の FSLW の RW 20 ほか） |
| 060turbo、MMU・割り込み・バスエラーあり | 20,000 | 887 件 |
| 060turbo の FPU 命令 | 2,000 | 1,593 件（FSAVE の長さと演算） |
| 68030、68040（変更前と変更後） | 各 20,000〜30,000 | 0 件（サイクル数も同じ。CAS と CAS2 のフラグを直す前） |

060turbo の FPU は Musashi060 の `fpu060_helper`（SoftFloat-2a 由来）と演算の細部が違い、まだ合わせて
いません。MMU を有効にした試験の違いは、割り込みやトレースと MMU が重なる所に集まっています。

## 既知の違い（Musashi060 と合わせないもの）

Musashi060 が 68060 として決めた所は合わせ、68040 以前の汎用の処理をそのまま使っている所は、
m68k-rs の振る舞い（WinUAE に合わせたもの）を残しました。

- BCD（ABCD、SBCD、NBCD）の N と V、10 進でない数字の結果: m68k-rs は WinUAE の式
- PACK と UNPK のメモリの順: Musashi060 はバイトを入れ替えて読む。m68k-rs は上位のバイトが先（資料どおり）
- ビットフィールドが 5 バイトにまたがるとき、書く幅、BFFFO のレジスタの位置: m68k-rs は資料どおり
- コプロセッサ ID 2〜7: Musashi060 は px68k の処理に吸い込まれる
- LINK A7: m68k-rs は元の A7 を積む（WinUAE）
- バスエラーのフレーム: Musashi060 は 68000 の形のフレームを積む。m68k-rs は形式 4（FSLW つき）
- FSAVE / FRESTORE の NULL フレーム: Musashi060 は 12 バイト、m68k-rs は 4 バイト（Amiga の Kickstart に
  合わせた上流の判断）
- 二重フォールトで止まる場合は、どちらも止まれば同じとする

## サイクル数

68060 のサイクル数は MC68060 User's Manual（M68060UM/AD Rev. 1、1994）10 章の表から取ります。
goose と同じく、命令は 1 つずつ（2 命令の同時発行なし）、キャッシュと ATC は当たる、分岐キャッシュの
予測なしの列を使います。Musashi060 のサイクル数は 68040 の表をもとにしたものなので比べません。
`crates/xnr-cpu` の `a_68060_takes_the_cycles_of_its_manual` がマニュアルの値 31 個を確かめます。
68060 がソフトに任せた命令（64 ビットの MUL/DIV、MOVEP、CAS2、CHK2/CMP2 など）は XNR がその場で
実行し、表の時間だけを数えます。実機ではボードのドライバのソフトが動く分、もっと時間がかかります。
