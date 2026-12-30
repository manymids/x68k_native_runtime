# XNR (X68K Native Runtime)

[English](README.md) | 日本語

X68000 のプログラムを、純正の ROM も OS も使わずに動かすランタイムです。Human68k の DOS コール、IOCS、浮動小数点（`$FE`）の働きを、ゲストの中の ROM や OS ではなく、XNR 自身が行います。Rust で書かれています。

> **純正の ROM、OS、フォントと、ゲームは入っていません。** 動かすプログラムやディスクイメージは、ご自分で正当に持っているものを使ってください。

## できること

- X68000 の実行ファイル、フォルダー、フロッピーイメージ（`.xdf`、`.2hd`）、ハードディスクイメージ（`.hdf`、`.hds`）のプログラムを動かす
- 画面（グラフィック、テキスト、スプライト、BG）、FM 音源、ADPCM、MIDI 出力
- キーボード、マウス、ゲームパッド 2 台
- 途中の保存と再開、メモリー 1〜12 MB、クロック 10〜100 MHz
- LLM（MCP）やスクリプトから操作する

## 動かし方

### Windows アプリ

できあがったものは [Releases](https://github.com/manymids/x68k_native_runtime/releases) から取れます。展開して `xnr-window.exe` を開いてください。

自分でビルドするには、[Rust](https://rustup.rs/) と Python 3.11 以降が要ります。C# のコンパイラは Windows に付いているものを使います。

```powershell
python tools/windows/build.py
```

`target/windows/xnr-window.exe` ができます。

ソフトは、`xnr-window.exe` と同じ場所の `games` フォルダーに、1 本ごとのフォルダーで置きます。

```text
games/
  mygame/
    game.txt    xnr play の引数を 1 行に 1 つ。最後の行がプログラムの名前
    title.txt   省略可。1 行目が表示名、2 行目が始め方の説明
    disk/       ディスクの中身。または disk.xdf、disk.2hd、disk.hdf、disk.hds のどれか
```

`game.txt` は、引数が要らなければプログラムの名前だけで足ります。検索パスや、先に常駐させるプログラムが要るときは、次のように書きます。

```text
--path
A:\;A:\BIN
--before
DRIVER.X
MYGAME.X
```

置いたソフトは「ファイル」メニューに出ます。元のファイルは書き換えません。ソフトは `saves` に作った写しで動き、セーブもそこに残ります。

### Android アプリ

64 ビット（arm64-v8a）の Android 8.0 以降で動きます。ビルドには、Android SDK（API 34、build-tools、NDK）と JDK、Rust の `aarch64-linux-android` ターゲットが要ります。

```powershell
python tools/android/build.py
```

`target/android/xnr.apk` ができます。ソフトは、端末の `Android/data/xnr.app/files/games` に、Windows アプリと同じ形で置きます。

### コマンドライン

```powershell
cargo build --release --workspace
```

付属の試験用プログラムを、対話の画面で動かす例です。`HELLO` と打つと `hello` と出ます。`exit` で終わります。

```powershell
target/release/xnr shell --drive tests/guest/hello
```

| コマンド | 働き |
|---|---|
| `xnr run FILE` | 実行ファイルを 1 つ動かし、結果を JSON で出す |
| `xnr run --mode app-only --drive フォルダーかイメージ NAME` | ドライブの中のプログラムを動かす |
| `xnr shell --drive フォルダーかイメージ` | コマンドを打って続けて動かす |
| `xnr mcp --drive フォルダーかイメージ NAME` | MCP で LLM から操作する |

`xnr` だけを打つと、すべてのコマンドと引数が出ます。

### 複数の VM と LLM

`xnr-hub` は、複数の VM をまとめて動かし、ブラウザのページと MCP から操作できるようにします。Windows 用です。

```powershell
target/release/xnr-hub --env demo demo-init
target/release/xnr-hub --env demo ui
```

使い方は [docs/hub.md](docs/hub.md) にあります。

## フォント

互換フォントを内蔵しています。本物の文字の形で表示したいときは、ご自分の実機から取り出した CGROM を、アプリでは `games/cgrom.dat` に置き、コマンドラインでは `--cgrom` で指定します。

## 制限

- 市販ソフトがすべて動くわけではありません。純正 ROM の内部に頼るプログラムは動かないことがあります。
- `CONFIG.SYS` と `AUTOEXEC.BAT` は読みません。必要な常駐プログラムは `--before`、ドライバは `--device` で指定します。
- 日本語入力（`ASK68K.SYS` など）、外付けの MIDI 音源、実物のゲームパッドでの動作は、十分に確かめていません。
- 装置の動きの一部は、資料で決まらず、実機でも確かめていません。[docs/device-sources.md](docs/device-sources.md) に書いてあります。
- 途中の保存は、XNR の版が変わると読めないことがあります。

## 開発

```powershell
# 書式、lint、テスト、ビルド、ファジング、許諾文の検査
.\tools\check.ps1
```

実機の ROM を使うテストは、`keropi/` にファイルが無ければ何もせずに通ります。

- [仕様](x68k_native_spec_v0.4.md)
- [設計の決定](docs/adr/)
- [装置の実装の出典](docs/device-sources.md)
- `xnr-hub` の設計：[全体](docs/hle-service-platform-design.md)、[常駐](docs/hub-daemon-design.md)、[等速再生](docs/hub-player-design.md)、[操作と記録](docs/hub-actions-design.md)

装置のコードを直すときは、ほかのエミュレータのソースを見ずに、公開されている資料から書いてください。理由は[ライセンスの監査](reports/license-audit.md)にあります。

## ライセンス

Copyright (C) 2026 manymids

[GNU General Public License](LICENSE) の第 3 版、またはそれ以降の版（`GPL-3.0-or-later`）で使えます。無保証です。

同梱しているほかの作者のソフトとフォントの許諾文は [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) に、来歴は [third_party/manifest.toml](third_party/manifest.toml) にあります。

X68000 と Human68k は、それぞれの権利者の製品です。XNR はそれらの権利者とは関係がありません。
