# xnr-hub の使い方

`xnr-hub` は、複数の VM をまとめて動かし、ブラウザのページ、コマンド、MCP から操作できるようにします。

```powershell
xnr-hub --env demo demo-init   # 試すための環境を作る
xnr-hub --env demo ui          # ページのアドレスを出す
xnr-hub --env demo mcp         # MCP サーバー（標準入出力）
xnr-hub --env demo stop        # VM を保存して終える
```

`xnr.exe` は `xnr-hub.exe` と同じ場所に置きます。コマンドの一覧は `xnr-hub` だけを打つと出ます。マクロを使うときだけ、先に `python tools/mpy/build.py` で実行役を作ります（MicroPython のソースを取り寄せ、Visual Studio の C コンパイラで作ります）。

## 常駐とジョブ

- `xnr-hub` は環境ごとに 1 つ常駐し、`call` / `job` / `mcp` / `ui` が同じ VM を扱います。`call` / `mcp` / `ui` は Hub が無ければ自動で起動し、VM はコマンドや MCP クライアントの終了後も残ります。`status` で状態を見て、`stop` で終えます（起動中の VM は状態を保存してから終わります。ジョブの実行中や、保存できない VM があるときは理由を示して断ります。`--force` を付けると保存せずに終わります）。VM もジョブも無く、UI のページも表示していないまま 10 分経つと自動で終わります。`env.vm.create` / `env.vm.clone` で作った VM は、次に起動した Hub にも残ります（起動中だった VM は、下の「続きから」で再開できます）。「the hub ends with that」と警告が出たら、別の端末で `xnr-hub --env DIR serve` を動かしておいてください。従来のように 1 プロセスだけで動かすには `--standalone` を付けます。
- 実行に時間のかかるサービス（`vm.app.run` / `vm.run_frames` / `vm.wait_until` / `vm.act` / `vm.replay` / `host.build`）とマクロはジョブです。通常は終了まで待って結果を返し、MCP の `service.call` に `detach: true`、CLI の `call` に `--detach` を付けると `job_id` をすぐ返します。実行中も、別の VM の操作と、その VM の画面取得・入力・`job.cancel` が使えます。取り消してもプログラムは一時停止で残り、`vm.run_frames` で続きから動きます（[設計](hub-daemon-design.md)）。

## ページ

- `xnr-hub ui` は、起動時に表示される `XNR_HUB_UI_URL`（`#token=` を含む URL 全体）から開いてください。トークンは Hub の起動ごとに変わり、無い要求・他サイトからの要求は 403 で拒否します。この URL を持つ人は承認できるので、他人や LLM に渡さないでください。
- `xnr-hub ui` のページは、CLI や MCP からの変化も含めて自動で更新されます。
- `xnr-hub ui` のページで、等速で、音も付けて遊べます。音は、ページを一度クリックすると出ます（音量はページで変えられます）。キーボード、ゲームパッド 2 つ、マウスが使えます。「一時停止」で止め、「続ける」で続きから動きます。人が遊んでいる間、LLM は画面の取得と入力だけができます。ページを閉じると 10 秒で一時停止します。

## ソフトとディスク

- ソフトの一覧から専用の VM を作れます。`xnr-hub ui` の「始める」、または `software.list` → `env.vm.create`（`software`）→ `vm.app.run`（返された `program`）。置き場所は環境の `software/` で、形は Windows アプリの `games` と同じです（`game.txt` と `disk` または `disk.xdf` / `.2hd` / `.hdf` / `.hds`）。既にある `games` は `env.yaml` の `software_dirs` に書けば使えます。イメージだけなら `xnr-hub software add FILE --program COMMAND.X` で登録します（登録は人だけ）。VM はディスクの写しを使い、元のファイルには書きません。VM を消すと、写しの中のセーブも消えます。以前に作った環境では、`env.yaml` の `capabilities_allowed` に `software.*` を足してください（[設計](hub-player-design.md)）。
- `env.yaml` の `shared_drives` は、VM の `shared_mounts` に書いた順に `D:` `C:` `B:` になります。

## 保存と再開

- VM の状態は、一時停止したとき、`env.vm.stop` か `xnr-hub stop` で止めたとき、進んだ後に 30 秒止まったままのときに、自動で保存します（VM ごとに最新の 1 つ）。ページの「続きから」か `env.vm.resume` で、その場面から再開します。`env.vm.start` と「最初から始める」は今までどおりです。ディスクへの書き込みは戻りません。XNR の版が変わると再開できないことがあります。

## LLM からの操作

- LLM が VM を操作する入口は `vm.act` です。「打つ → 待つ → 画面と新しい文字を返す」を 1 回で行い、何で止まったかを `stopped_by` で返します。MCP の固定ツールなので、探さずに使えます（例：`{"vm": "play", "steps": [{"type": "dir\n"}]}`、[設計](hub-actions-design.md)）。
- 1 つずつ操作するときの入力は `vm.input.key` / `type` / `joystick` / `mouse` / `clear`（権限 `vm.input`）。MCP では画面を画像として返します。契約に無い引数や範囲外の値は、直し方を示して拒否します。

## 記録と再生

- 人の操作を `xnr-hub ui` のページで記録し、同じ操作をコマ単位でやり直せます。「今の場面から記録する」か「プログラムの最初から記録する」で始め、終えたら名前を付けます（最長 10 分）。**記録中に打った文字は、すべて環境の `recordings/` のファイルに残ります。** 再生はページの「再生する」か `vm.replay`（一覧は `recording.list`）で、記録と違う動きになったら、何コマ目まで同じだったかを示して止まります。記録を作り、消し、中身を読めるのは人だけです。ディスクの中身は記録に入らないため、得点などを自動で書くゲームは、2 回目から食い違うことがあります。そのときは、同じソフトから新しく作った VM で再生してください。以前に作った環境では、`env.yaml` の `capabilities_allowed` に `recording.*` を足してください（[設計](hub-actions-design.md)）。

## ARCL の機種をつなぐ

- `env.yaml` の VM に `backend` を書くと、`xnr worker` の代わりに ARCL v0.6 の MCP サーバー(TOWNS、MSX の openMSX、PC-98、goose、arcl_windows_x68k、`xnr mcp` など)を子プロセスとして標準入出力で起動し、その VM を動かします。`backend` を書かない VM は今までどおり `xnr worker` です。`profile` は VM ごとに機能(メモリ)と操作の段階(`x68k-ext-lab` だけが XNRSVC を使える)を決めるものなので、必須のまま残しています。ARCL の VM では X68000 の `profile` は効かず、機能と操作の段階はサーバーのコマンドライン(`--mcp-layers` の層、`--allow-write` など)で決まります。`env.vm.start` の答えにその機械の `machine` と使えるツールの一覧が出ます(`memory_mb` `clock_mhz` `writable` `shared_mounts` は書けません)。

  ```yaml
  vms:
    - vm_id: msx
      profile: x68k-10mhz-base
      backend:
        kind: arcl
        command:
          - C:/openMSX/openmsx.exe
          - -machine
          - C-BIOS_MSX2+
          - -mcp
          - -mcp-layers
          - all
        cwd: C:/openMSX            # 省略すると VM の作業フォルダ(workspace/vms/msx)
        env:
          OPENMSX_SYSTEM_DATA: C:/openMSX/share
  ```

  `command` `cwd` `env` の値の中の `{work}` は VM の作業フォルダ、`{out}` はスナップショットのフォルダ(`instances/VM/snapshots`)、`{vm}` は VM の ID に置き換わります。`command` の先頭は絶対パスか PATH にある名前にしてください(相対パスは Hub のフォルダから見ます)。一行の `[a, b]` の書き方はカンマで分けるので、`l0,l1,l2` のようにカンマを含む引数は上の例のように行ごとに書きます。
- サーバーは最初に必要になったとき(`env.vm.start` など)に起動し、`initialize` → `notifications/initialized` → `tools/list` → `arcl_status` で、機種、fps、画面の大きさ、features、ツールの一覧を覚えます。`env.vm.start` と `env.vm.list` の応答に `backend: "arcl"`、`machine`、`tools` が入ります。標準入力を閉じるとサーバーは終わります(ARCL 12.13)。
- Hub のサービスは次のように ARCL の呼び出しに置き換わります。応答の形は worker と同じで、`vm_frame` は ARCL の `frame`、`vm_virtual_cycles` も `frame` です(ARCL はサイクルを数えないため)。

  | サービス | ARCL | 備考 |
  |---|---|---|
  | `vm.run_frames` | `arcl_run {frames}` | そのまま。ジョブは今までどおり約 50 ms 分ずつに分けて進めるので、その間も画面取得や入力ができます。ブレークポイントで止まれば `stop_reason: "breakpoint"` と `break` |
  | `vm.screen.capture` | `arcl_screenshot` | そのまま(PNG)。`path` は Hub が VM のスナップショットのフォルダに保存します |
  | `vm.console.read` | `arcl_console_read` | そのまま(`lines`) |
  | `vm.input.key` / `joystick` | `arcl_key` / `arcl_joypad` | `press` / `release` はそのまま。`tap` は worker と同じく `frames`(既定 2)押して、離して 1 フレーム進めるので、`arcl_key {tap, frames}` の後に `arcl_run {frames: 1}` を呼びます。キー名は小文字にし、`enter` `esc` `bs` `ins` `del` `yen` を ARCL の名前に直します。機種だけのキーはそのまま渡り、知らない名前はサーバーが断ります |
  | `vm.input.type` / `mouse` / `clear` | `arcl_type` / `arcl_mouse` / `arcl_clear_input` | そのまま。`arcl_type` の `frames` は 1 文字ごとの長さとして渡します(フレーム数は機種の実装によります) |
  | `vm.state.save` / `load` | `arcl_save_state` / `arcl_load_state {slot}` | `name` をそのまま `slot` にします。英数字と `_` `-` の 64 文字までで、それ以外は断ります |
  | `vm.wait_until` | Hub 側で組み立て | `console_match` と `text` が 1 つだけなら `arcl_run {text_match}` に任せます(その前に今のコンソールも見ます)。`still` `screen_stable` `changed` と条件の並び(`vm.act` の `until`)は、数フレームずつ進めて `arcl_screenshot` を比べます。`still` は 2 枚の絵を行き来するだけ(点滅するカーソル)なら止まっているとみなし、`screen_stable` は 1 点も変わらないことを求めます。`ready`(キー待ち)は ARCL からは分からないので、並びの中では成り立たず、単独では断ります。`virtual_cycles` も断ります。仮想時間の `timeout` は fps でフレーム数にします |
  | `vm.act` | 上の組み合わせ | `worker.mark` と `worker.text`(新しく出た行)は、Hub が `arcl_console_read` の差分で作ります |
  | 保存と再開(`env.vm.stop` / `env.vm.resume`、30 秒止まったとき) | `arcl_save_state {slot: "xnr-hub-auto"}` | サーバーが応答の `path` で言うファイルを Hub が読み、自動保存のファイルに入れます。再開では新しいサーバーに `xnr-hub-resume` を一度保存させてそのファイルの場所を知り、中身を保存しておいた状態で書き換えてから `arcl_load_state` します。`path` を返さないサーバー、別のコンピューターのサーバーでは、保存できない理由を示して断ります(`xnr-hub stop` は `--force` が要ります)。スロットのファイルのほかに付属のファイルを持つサーバー(openMSX の `.arclpic`)では、再開の直後の 1 枚目の絵が違うことがあります |
  | `vm.arcl.call {tool, args}` | 任意の `tools/call` | 新しいサービスです(権限 `vm.arcl`。メモリへの書き込みを含むサーバーのどのツールにも届くので、`vm.*` には含まれません。使う env は `capabilities_allowed` に `vm.arcl` を名前で書きます。`*` だけはすべてを許します)。そのサーバーのツールを名前で呼び、応答の payload を `result` に、絵を画像として返します。`towns_ym2612`、`pc98_gdc`、`x68k_calls`、`arcl_step`、`arcl_breakpoint` など、Hub にサービスの無いものはこれで使います。機械を進めたり戻したりすることがあるので、`vm.state.load` と同じく他の人やジョブが進めている間は断ります。worker の VM では断ります |

- ARCL に対応するものが無いサービスは、理由を付けて「unsupported for backend arcl」と断り、VM はそのまま続けられます: `vm.app.run`(何を動かすかは `command` で決まります。`arcl_mount` や `arcl_command` を持つサーバーでは `vm.arcl.call` で)、`vm.file.list/read/write`、`vm.abi.trace/coverage`(`vm.arcl.call` で `x68k_calls` など)、記録と再生、ページで人が遊ぶこと(等速の絵と音の流れは ARCL に無いため)。ページの画面は `vm.screen.capture` で見ます。
- 機械どうしの接続(ARCL 12.12 `arcl_link`)はまだ使いません。Hub がつなぐときは、片方の VM を 1 切れ進めるたびに `arcl_link {action: "recv"}` で出てきたバイトを取り、もう片方の次の切れの前に `arcl_link {action: "send"}` で渡します。そのために `arcl_link` に要るのは、ポートの一覧(`list`: `name` `kind` `open`)、時間を進めずにゲストが送ったバイトを取り出せること(`recv`、`max_bytes`)、送ったバイトが時間を進めたときにゲストから読めること(`send`)、ポートの状態(`status`: 溜まっているバイト数など)、それに `features` の `"link"` です。入れる場所は `crates/xnr-hub/src/arcl.rs` の `link_hook` と `run` の中の「ARCL v0.6 12.12 hook」です。
