# XNR (X68K Native Runtime)

[English](README.md) | 日本語

X68000 のプログラムを、純正の ROM も OS も使わずに動かすランタイムです。Human68k の DOS コール、IOCS、浮動小数点（`$FE`）の働きを、ゲストの中の ROM や OS ではなく、XNR 自身が行います。Rust で書かれています。

> **純正の ROM、OS、フォントと、ゲームは入っていません。** 動かすプログラムやディスクイメージは、ご自分で正当に持っているものを使ってください。

## できること

- X68000 の実行ファイル、フォルダー、フロッピーイメージ（`.xdf`、`.2hd`）、ハードディスクイメージ（`.hdf`、`.hds`）のプログラムを動かす
- 画面（グラフィック、テキスト、スプライト、BG）、FM 音源、ADPCM、MIDI 出力
- キーボード、マウス、ゲームパッド 2 台
- 途中の保存と再開、メモリー 1〜12 MB、クロック 10〜100 MHz
- X68000 の CPU（68000）と X68030 の CPU（68EC030、FPU 付き 68EC030、68030）、それに 68040 と 68060（MC68EC060、または FPU・MMU・ローカルメモリ付きの 060turbo）
- X68030 Serenity 拡張の Sylvia（スプライトエンジン）と Olivia（3D エンジン）
- まーきゅりーゆにっと（PCM と YMF288。`--ext mercury`。はじめは付いていません）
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

X68030 として動かすには、`game.txt` に `--cpu` と `68030`（または `68ec030`、`68ec030+fpu`、`68040`、`68060`、`060turbo`）を 1 行ずつ足します。`--ext` と `sylvia,olivia` を足すと Sylvia と Olivia が付きます。Android アプリと Linux アプリでも同じ書き方です。

`68060` は CPU を MC68EC060（FPU と MMU なし）にした X68030、`060turbo` は 060turbo ボードを付けた X68030 で、FPU と MMU、`$10000000` からの 16 MB のローカルメモリがあります（`--local-mem` と `32`、`64`、`128` で増やせます）。クロックは `--clock` がなければ 50 MHz です。ボードのドライバは要りません。68060 がソフトに任せた命令は、ドライバと同じように XNR が実行します。命令と例外は windows_x68k_mcp の Musashi 4.60 の 68060 拡張（このリポジトリの作者のもの）と 1 命令ずつ比べて合わせ、サイクル数は MC68060 User's Manual の 10 章の表から取っています（[tools/m68060](tools/m68060/README.md)）。

Windows アプリでは、CPU、Sylvia/Olivia、まーきゅりーゆにっとを「CPU」「拡張」メニューでも選べます（はじめは 68000 で、拡張なし）。`game.txt` に指定があるソフトは、そちらが優先されます。

置いたソフトは「ファイル」メニューに出ます。元のファイルは書き換えません。ソフトは `saves` に作った写しで動き、セーブもそこに残ります。

### Android アプリ

64 ビット（arm64-v8a）の Android 8.0 以降で動きます。ビルドには、Android SDK（API 34、build-tools、NDK）と JDK、Rust の `aarch64-linux-android` ターゲットが要ります。

```powershell
python tools/android/build.py
```

`target/android/xnr.apk` ができます。ソフトは、端末の `Android/data/xnr.app/files/games` に、Windows アプリと同じ形で置きます。

### Linux アプリ

Linux 用の `xnr-window` は、画面を X Window System（Wayland では Xwayland）のウィンドウに出し、音を `pw-cat`、`pacat`、`aplay` のうち入っている最初のもので鳴らします。ビルドに追加のライブラリは要りません。

```sh
cargo build --release -p xnr-cli -p xnr-linux
target/release/xnr-window --play mygame
```

`xnr` と `games` フォルダーは自分と同じ場所から探します。別の場所は `--xnr` と `--games` で指定します。なければ `games` は `~/.local/share/xnr/games` で、ディスクの写しと途中の保存はどちらの場合も `~/.local/share/xnr` に置きます。`--run` のあとに `xnr play` の引数を書くと、ゲームの代わりにそれを動かします。`--cpu`、`--ext`、`--memory`、`--clock` は `--run` より前に書きます。メニューはありません。F11 で途中を保存、F12 で再開、Scroll Lock でカーソルキーと Z、X をジョイスティック（ポート 0）に切り替えます。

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

### MCP(ARCL v0.6)

`xnr mcp` は ARCL 共通仕様 v0.6([arcl_common_spec.md](arcl_common_spec.md) の 12 章)を標準入出力で話します。`arcl_status` は `"arcl_spec": "0.6"` を返します。

- オプション: `--layers l0,l1,l2`(control は常に有効)、`--allow-write`(`arcl_write_mem` と `arcl_write_registers` に必要)、`--out フォルダー`(`path` で名前を付けるファイル)、`--state-dir フォルダー`(名前付きの状態)、`--call-seconds N`。
- 名前付きの状態: `arcl_save_state {"slot": "名前"}` は `名前.state`(英数字と `_` `-`、64 文字まで)を `--state-dir` に、`--state-dir` が無ければ `--out` の中の `arcl-state` に置きます。同じ名前でもう一度保存すると上書きし、ファイルはサーバが終わっても残ります。`path` は今までどおり `--out` に新しいファイルを作ります。読み込むと、保存した時点で押していたキー、ジョイパッド、マウスのボタンに戻ります。
- `frames` が上限(`arcl_run` は 36000、tap は 3600)を超えると `limit_exceeded`、1 未満は `bad_argument` です。`arcl_screenshot` の `grid` は元の画面のドット数で、`true` は 8 です。
- どの応答にも `machine`(`x68k`)、`frame`、`state`(`paused` か `running`)、`running` が付きます。プログラムが終わったときは `paused` で `ended: true` です。失敗は `isError` で `{"error": {"code", "message"}}`。仕様のコードのほか、終わったプログラムには `ended` を使います。
- 番地は整数か、`0x`・`$`・末尾 `h` の付いた 16 進文字列です。`arcl_key`・`arcl_joypad`・`arcl_mouse` の tap は `frames`(既定 1)ちょうど進めます。
- キー名は大文字小文字を区別せず、小文字で返します。共通名は `a`〜`z` `0`〜`9` `f1`〜`f10` `return`(`enter`)`space` `escape`(`esc`)`backspace`(`bs`)`tab` `shift` `ctrl` `up` `down` `left` `right` `home` `insert`(`ins`)`delete`(`del`)`minus` `comma` `period` `slash` `semicolon` `colon` `at` `leftbracket` `rightbracket` `backslash`(`yen`)`caret` `underscore`。X68000 には `=` のキーがありません。`equal` は `-` の右の `caret` の別名です(`arcl_type` は `=` を SHIFT と `-` で打ちます)。X68000 だけのキー: `kana` `romaji` `code` `capslock` `hiragana` `zenkaku` `xf1`〜`xf5` `undo` `help` `clr` `rollup`(`pagedown`)`rolldown`(`pageup`)`break` `copy` `symbol` `register` `opt1` `opt2` `lshift` `rshift` `lctrl` `rctrl` `kp0`〜`kp9` `kp_enter` `kp_plus` `kp_minus` `kp_multiply` `kp_divide` `kp_equals` `kp_comma` `kp_period`。ジョイパッドのボタンは `up` `down` `left` `right` `a` `b`(ポート 0 と 1)。
- ブレークポイントは `exec`、`write`(メインメモリのバイトが変わったとき)、`read` と `access`(プロセッサ自身の読み書き)。`arcl_disasm` はまだありません。`arcl_run` が止まるのは `until_break` を付けたときだけです。連続実行(`arcl_resume`)中はデバッガと同じくいつでも止まり、そのあと `arcl_status` と `arcl_pause` の応答に `break` が入ります。レジスタ値は番地と同じく `"0x"` の 16 進文字列で返します。
- 命中位置の精度(ARCL v0.6 12.10): `exec` はその番地の命令を実行する前に止まります。`write` はメインメモリのバイトを別の値にした命令(またはその中の転送)の後で見つけ、`pc` はその命令の先頭です。同じ値をもう一度書いても見えず、XNR が自分で答える DOS・IOCS の 1 回の呼び出しの中で元に戻った変化も見えません。`read` と `access` はプロセッサ自身のアクセスだけを見ます。DMA コントローラのアクセスと、XNR が自分で答える DOS・IOCS の呼び出しの中のアクセスは見えません。命令の先頭から 14 バイト以内か、次の命令の先頭から 4 バイト以内のワード読み出しは命令のフェッチ(68000 のプリフェッチ)とみなして数えないので、自分のすぐ先のコードを読むプログラムの読み出しは見えません。

### 複数の VM と LLM

`xnr-hub` は、複数の VM をまとめて動かし、ブラウザのページと MCP から操作できるようにします。Windows 用です。

```powershell
target/release/xnr-hub --env demo demo-init
target/release/xnr-hub --env demo ui
```

使い方は [docs/hub.md](docs/hub.md) にあります。

Hub の VM は、`xnr worker` の代わりに ARCL v0.6 の MCP サーバー(TOWNS、MSX の openMSX、PC-98、goose、arcl_windows_x68k、`xnr mcp`)でも動かせます。`env.yaml` の VM に `backend: {kind: arcl, command: [...]}` を書くと、`vm.run_frames` は `arcl_run` に、`vm.screen.capture` は `arcl_screenshot` に、というように置き換わり、機種だけのツールは新しいサービス `vm.arcl.call`(権限 `vm.arcl`。`vm.*` には含まれないので、env に名前で書きます)で呼べます。書き方と対応表は [docs/hub.md](docs/hub.md) の「ARCL の機種をつなぐ」にあります。

## フォント

互換フォントを内蔵しています。本物の文字の形で表示したいときは、ご自分の実機から取り出した CGROM を、アプリでは `games/cgrom.dat` に置き、コマンドラインでは `--cgrom` で指定します。

## 制限

- 市販ソフトがすべて動くわけではありません。純正 ROM の内部に頼るプログラムは動かないことがあります。
- `CONFIG.SYS` と `AUTOEXEC.BAT` は読みません。必要な常駐プログラムは `--before`、ドライバは `--device` で指定します。
- 日本語入力（`ASK68K.SYS` など）、外付けの MIDI 音源、実物のゲームパッドでの動作は、十分に確かめていません。
- 装置の動きの一部は、資料で決まらず、実機でも確かめていません。[docs/device-sources.md](docs/device-sources.md) に書いてあります。
- 途中の保存は、XNR の版が変わると読めないことがあります。
- X68030 は「CPU が速い X68000」として動きます。X68030 の IPL ROM、12 MB を超えるメモリー、$00FFFFFF より上の 32 ビットのアドレス空間はありません（アドレスの上位 1 バイトは見ません）。Sylvia と Olivia は仕様書どおりに作ったもので、ほかの実装と見比べてはいません。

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
