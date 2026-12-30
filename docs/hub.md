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
