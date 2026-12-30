# HLE利用サービスプラットフォーム設計書（XNR基盤版）

- 作成日：2026-12-29（2026-12-29 実装反映更新）
- 文書状態：実装済み（Phase 0〜7、人間による実操作確認・受入判定前）
- 元構想：`hle_service_platform_concept_v0.2.md`（2026-12-28）
- 対象基盤：X68K Native Runtime（XNR、基準版タグ `platform-base-v1` / コミット `6aa2450`）
- 実装・検証記録：`hp0-baseline.md`、`hp1-review.md`、`hp2-ipc-bench.md`、`hp2-review.md`、`hp3-hle-t12.md`、`hp4-security-review.md`、`hp7-evolution.md`

---

## 1. 本設計書の目的と位置づけ

本書は、`hle_service_platform_concept_v0.2.md` の構想を、現在稼働している **X68K Native Runtime（XNR）** の上に具体化するための技術設計書である。

既存の XNR（単体エミュレーター／ゲーム実行／CLI・Windows・Android フロントエンド）の互換性・品質ゲートを一切壊さず、**既存クレート群を「1 台の仮想 X68000 エンジン」として内包する上位プラットフォーム層**を段階的に構築する方針を採る。

---

## 2. Phase 0 棚卸し：構想前提と現行 XNR（`6aa2450`）のギャップ分析

構想書 2.1（E-01〜E-08）および各章の要求に対し、現行 XNR がすでに満たしている資産と不足している要素を整理する。

| 構想の要求・前提 | 現行 XNR（`6aa2450`）の実態 | ギャップ・設計上の対応 |
|---|---|---|
| Rust 製 HLE/LLE 基盤（E-01〜E-04） | 10 クレート構成（`xnr-types`, `xnr-machine`, `xnr-cpu`, `xnr-abi`, `xnr-kernel`, `xnr-iocs`, `xnr-sound`, `ymfm-opm`, `xnr-observe`, `xnr-cli`）。全ワークスペース `unsafe_code = "forbid"`。DOS 114 / IOCS 169 / FE 151 コール対応＋LLE デバイス（CRTC/MFP/DMAC/SCC/OPM/ADPCM/MIDI/SASI/SCSI）完備 | 基準版として `6aa2450`（または専用タグ `platform-base-v1`）を凍結して利用可能 |
| インスタンスの独立性（P-02, Q-01） | `Session`, `RamBus`, `M68kCpu`, `P1Service`, `Dos` はすべてインスタンス所有の構造体であり、**グローバル可変状態は無い** | 将来的な同一プロセス多重化も可能だが、構想 5.4 に従い初期は **1VM = 1子プロセス（`xnr worker`）** で障害隔離を優先する |
| 状態保存・復元・分岐複製（7.1, 12.1, UC-08） | `xnr_types::keep!` による完全スナップショット機構を実装済み（CPU・RAM・VRAM・デバイス・DOS・開いているファイル整合検査）。`xnr mcp` にも `arcl_save_state` / `arcl_load_state` あり | 構想 7.1 の「初期は停止複製のみ」より進んでおり、**実行中スナップショットからの分岐複製（UC-08）も Phase 2 から実現可能** |
| ホストファイル境界（E-07, 10.3） | `crates/xnr-kernel/src/vfs.rs` が Shift_JIS 境界、`..` のルート固定、シンボリックリンク／ジャンクション／リパースポイント拒否、Windows ハンドル保持による TOCTOU 防止を実装済み | XNR 単体の境界は堅牢。プラットフォーム側で「割付フォルダが `workspace.root` 配下に限られること」と「環境内から割付変更不可」を強制する |
| 契約ベースの外部サービス口（6.2） | `crates/xnr-cli/src/service.rs` に `xnr describe` / `xnr invoke`（信頼済み設定＋非信頼要求、参照 ID 解決、ホストパス非漏洩、資源上限・キャンセル）が実在 | 既存の `spec/service/` 契約を土台に、複数 VM（`vm_id` 必須）・非同期ジョブ・マクロ合成を扱える上位契約へ拡張する |
| MCP 窓口（E-08, 9 章） | `crates/xnr-cli/src/mcp.rs` に stdio JSON-RPC の ARCL 互換 MCP サーバーが実在（画面・音声・キー・メモリ・ブレークポイント・状態保存・呼び出しトレース） | 現行は 1VM 固定かつ静的ツール一覧。プラットフォーム側 `xnr-hub` にマルチ VM・固定正規ツール＋動的公開・MCP 2026-07-28 準拠の MCP サーバーを新設する |
| 仮想ハード拡張の起点（11 章） | `--memory 1-12`（MB）、`--clock 10-100`（MHz）がすでに実装済み。ただしドライブ上限は `DRIVES = 4`（`A:`〜`D:`） | 基準プロファイル（10 MHz / 2 MB）を厳格に維持しつつ、拡張プロファイルで `DRIVES` 拡張や拡張画面・仮想デバイスを分離提供 |
| MicroPython 共通マクロ基盤（8 章） | 未統合（現行 XNR はゲスト内で `micropython.x` を動かした実績はあるが、ホスト側マクロ基盤は未実装） | 別プロセス `mpy-worker`＋JSON-RPC over stdio で新設する |
| ホスト側 OS 隔離（10.4, Q-06） | 現行はプロセス内検査＋VFS サンドボックスのみ。Windows Job Object / Restricted Token / AppContainer 等の OS 隔離は未実装 | `xnr-hub` のプロセス起動層へ段階導入（Phase 4 まで `host.build` は非公開） |

---

## 3. 全体アーキテクチャとクレート／プロセス構成

### 3.1 論理構成とプロセス境界

```mermaid
flowchart TB
    Human[人間: GUI / CLI] --> Hub
    LLM[LLMクライアント] -->|MCP stdio / HTTP| Hub

    subgraph Hub["xnr-hub (単一Rustプロセス: 権限・契約の正本)"]
        MCP[MCPゲートウェイ<br/>固定正規ツール + 動的公開]
        API[人間向け CLI / ローカルAPI]
        Router[共通サービスルーター]
        Reg[サービスレジストリ<br/>版管理・Draft/Trial/Published]
        Policy[環境権限ポリシー検査<br/>env.yaml 読取専用]
        Jobs[非同期ジョブ管理<br/>実時間/仮想時刻タイムアウト]
        Bus[VM間イベント・メッセージバス]
        InstMgr[インスタンス管理]
        HostSvc[ホストサービス仲介]

        MCP --> Router
        API --> Router
        Router --> Reg
        Router --> Policy
        Router --> Jobs
        Router --> InstMgr
        Router --> HostSvc
        Router --> Bus
    end

    InstMgr -->|JSON-RPC over stdio<br/>1VM = 1プロセス| W1["xnr worker (vm-a)<br/>XNR HLE/LLE + keep!"]
    InstMgr -->|JSON-RPC over stdio| W2["xnr worker (vm-b)<br/>XNR HLE/LLE + keep!"]
    InstMgr -->|JSON-RPC over stdio| W3["xnr worker (vm-c)<br/>XNR HLE/LLE + keep!"]

    Router -->|JSON-RPC over stdio<br/>別プロセス隔離| MPY["mpy-worker<br/>MicroPython共通マクロ基盤"]
    MPY -->|service.call / job.wait| Router

    HostSvc -->|許可資源のみ| OS["ホストOS資源<br/>workspace.root / 隔離ビルド"]
    W1 -.->|VFSサンドボックス| D1["workspace.root/vm-a"]
    W2 -.->|VFSサンドボックス| D2["workspace.root/vm-b"]
    W3 -.->|VFSサンドボックス| D3["workspace.root/vm-c"]
```

### 3.2 ワークスペースへのクレート配置案

既存 10 クレートへの変更を最小限に抑えるため、以下の 2 クレート＋1 サブコマンドを追加する構成とする。

| 追加単位 | 責務 | 既存クレートとの関係 |
|---|---|---|
| `crates/xnr-platform`（新規 lib） | サービス契約型、レジストリ、版・承認状態機械、環境ポリシー検査、ジョブ管理、VM 間バス、ワーカー IPC クライアント、MicroPython 実行器管理 | `xnr-types`, `xnr-observe` のみ参照（エミュレーター内部へ直接依存しない） |
| `crates/xnr-hub`（新規 bin） | 単一ホスト実行環境の起動、MCP サーバー、ローカル CLI/GUI 向け制御 API、Windows Job Object 等による子プロセス管理 | `xnr-platform` を利用し、`xnr worker` と `mpy-worker` を子プロセス起動 |
| `xnr worker`（`xnr-cli` にサブコマンド追加） | 1 台の仮想 X68000 を JSON-RPC over stdio で駆動する常駐ワーカー。既存 `mcp.rs` の実行ループ・`Session`・`keep!`・`screen`・`sound`・`watch` を再利用 | `xnr-kernel`, `xnr-machine`, `xnr-sound` を直接駆動 |

### 3.3 初期プロセス構成の根拠と将来の統合余地

- **初期（Phase 1〜5）**：1VM = 1 `xnr worker` プロセス、1 `mpy-worker` プロセス。
  - 理由：① ゲストやマクロの暴走・無限ループ・想定外パニックをプロセス単位で即時 `kill` して他 VM と `xnr-hub` を保護できる、② 複数 VM が OS スケジューラ上で真に並列実行できる、③ 既存 XNR の実行ループをそのまま活かせる。
- **IPC コスト対策**：画面フレーム（最大 768×512×2 B ≈ 768 KB）は毎フレーム転送せず、`vm.screen.capture` 要求時または GUI 表示用の共有メモリ／間引き転送とし、T-08 で遅延・スループットを実測する。実用上のボトルネックが確認された場合のみ、XNR のグローバル状態ゼロ特性を活かして `xnr-hub` 同一プロセスへのスレッド統合を検討する。

---

## 4. 共通サービス契約・レジストリ・ジョブ管理

### 4.1 統一サービス契約（`ServiceContract`）

既存 `spec/service/` の考え方を継承し、すべての入口（CLI / GUI / Human68k / MicroPython / MCP）が単一の正本定義を参照する。

```json
{
  "service_id": "vm.app.run",
  "version": "1.0.0",
  "title": "Run guest program on a virtual X68000",
  "target": "vm",
  "execution": "job",
  "mutates_state": true,
  "capabilities": ["vm.exec"],
  "input_schema": {
    "type": "object",
    "required": ["vm", "path"],
    "properties": {
      "vm": { "type": "string", "description": "対象VM ID（1台構成でも必須）" },
      "path": { "type": "string" },
      "args": { "type": "array", "items": { "type": "string" } },
      "timeout": {
        "type": "object",
        "properties": {
          "clock": { "enum": ["real", "virtual"] },
          "seconds": { "type": "number", "minimum": 0.1 }
        }
      }
    }
  },
  "output_schema": {
    "type": "object",
    "properties": {
      "job_id": { "type": "string" },
      "vm_virtual_cycles": { "type": "integer" }
    }
  },
  "lifecycle": "published",
  "implementation": { "kind": "builtin" }
}
```

### 4.2 初期組み込みサービス一覧

| 種別 | `service_id` | 実行方式 | 概要 |
|---|---|---|---|
| 環境管理 | `env.vm.list` / `create` / `start` / `stop` / `destroy` / `clone` | sync | VM の一覧・生成・起動・停止・破棄・複製（停止複製および `keep!` スナップショット分岐複製） |
| 環境管理 | `env.policy.describe` | sync | 現在の承認済み環境ポリシー（読取専用）の照会 |
| VM 操作 | `vm.app.run` | job | ゲスト内プログラムの実行（既存 `xnr invoke` / `Session::run` 相当） |
| VM 操作 | `vm.step` / `vm.run_frames` | sync / job | 命令・フレーム単位の実行 |
| VM 操作 | `vm.act` | job | 入力・待ち・画面と文字の取得を 1 回で行う（[hub-actions-design.md](hub-actions-design.md)） |
| VM 操作 | `vm.replay` / `recording.list` | job / sync | 人が記録した操作をコマ単位でやり直す・一覧（権限 `recording.use`。記録・命名・削除は人だけ） |
| VM 操作 | `vm.wait_until` | job | `ready` / `text` / `still` / `changed` / `screen_stable` / `console_match` / `job_exit` / `virtual_cycles` 条件待ち（必ず実時間上限を併設） |
| VM 操作 | `vm.screen.capture` / `vm.console.read` | sync | 画面 PNG・テキストコンソール取得（取得時点の `vm_virtual_cycles` を必ず付与） |
| VM 操作 | `vm.input.key` / `vm.input.type` / `vm.input.joystick` / `vm.input.mouse` / `vm.input.clear` | sync | 入力イベント送出（権限 `vm.input`。`type` と `tap` は VM の時間も進める） |
| VM 操作 | `vm.file.list` / `read` / `write` / `import` / `export` | sync | VM に割り当てられたドライブ配下でのファイル授受（環境内アーティファクト ID 経由） |
| VM 操作 | `vm.state.save` / `vm.state.load` | sync | `keep!` スナップショットの保存・復元 |
| VM 観測 | `vm.abi.trace` / `vm.abi.coverage` | sync | 既存 `xnr-observe`（`x68k_calls` / `x68k_coverage`）による HLE 境界トレース取得 |
| VM 間通信 | `bus.publish` / `bus.receive` | sync / job | トピック指定の非同期メッセージ配送（仮想時刻・送信元 `vm_id` 付き） |
| ジョブ管理 | `job.status` / `job.wait` / `job.cancel` | sync / job | 実行中ジョブの状態照会・待機・キャンセル |
| ホスト仲介 | `host.artifact.put` / `get` / `host.convert_image` | sync / job | 許可済みホストサービス（`host.build` は Phase 4 の OS 隔離確認後に追加） |
| 拡張管理 | `macro.register` / `macro.test` / `macro.promote_trial` / `macro.disable` | sync / job | MicroPython 合成サービスの登録・検証・試験公開・無効化（**`Published` への昇格は MCP へ公開しない**） |

すべての入口からの呼び出しは、実行前に `xnr-hub` が契約の `input_schema` と照合する（`xnr_platform::schema::check_arguments`）。未知の引数・型・範囲の誤りは、引数名と近い候補を示して拒否し、監査ログに残す。合成サービスの `macro.test` の `test_args` も同じ検査を受ける。MCP の応答では、結果中の `png_base64` を画像コンテンツへ移し、`png_content_index` に `content` 内の位置を残す（CLI・マクロ・UI は従来どおり `png_base64`）。

### 4.3 ジョブと時刻契約

- すべての VM 結果オブジェクトに `vm_virtual_cycles`（10 MHz 基準サイクル）と `vm_frame` を付与する。
- `timeout` は必ず `clock: "real" | "virtual"` を明示する。`clock: "virtual"` 指定時でも、`xnr-hub` 側が環境ポリシーの `limits.job_timeout_seconds` を実時間ハード上限として強制し、VM 停止による永久待ちを防ぐ（T-13）。

---

## 5. 複数 VM 管理・通信・ゲスト側入口

### 5.1 インスタンスライフサイクルとスナップショット分岐

```mermaid
stateDiagram-v2
    [*] --> Created: env.vm.create
    Created --> Running: env.vm.start
    Running --> Stopped: env.vm.stop / 異常終了
    Stopped --> Running: env.vm.start (再起動)
    Running --> Running: vm.state.save / load
    Stopped --> Created: env.vm.clone (ディスク+構成複製)
    Running --> Running: env.vm.clone (keep!スナップショット分岐)
    Stopped --> [*]: env.vm.destroy
```

- 各 VM は独立した作業ディレクトリ `workspace.root/vms/<vm_id>/` を所有し、既定では他 VM とドライブを共有しない。
- 共有が必要な場合のみ `env.yaml` の `drives.shared` に明示宣言し、共有フォルダとしてマウントする。

### 5.2 VM 間通信の 3 経路

1. **オーケストレーション経由の同期転送**：MicroPython マクロが VM A から `vm.file.export` / `vm.console.read` で結果を受け取り、VM B へ `vm.file.import` / `vm.input.*` で渡す（初期実証シナリオ 13.1 の主経路）。
2. **ホスト内メッセージバス（`bus.publish` / `bus.receive`）**：`xnr-hub` 内の有界キュー（トピック別・サイズ上限あり）で非同期メッセージを配送。
3. **明示的共有ドライブ**：`env.yaml` で宣言された共有フォルダを介したファイル交換。

### 5.3 Human68k（ゲスト側）からのサービス呼出入口（Q-04 の設計案）

既存の X68000 ソフト互換（DOS/IOCS 番号体系）を汚さず、ゲスト側から許可されたプラットフォームサービスを呼ぶ方式として、**仮想キャラクタデバイス＋専用 CLI コマンド併用方式**を採る。

- **仮想デバイス `XNRSVC`**（`xnr worker` が拡張プロファイル時に組み込む仮想キャラクタデバイス）：
  - ゲストが `_OPEN("XNRSVC", RW)` → JSON-Lines 要求を `_WRITE` → `_READ` で応答を受信する。
  - DOS コール番号を消費せず、既存の `COMMAND.X` や C プログラムから標準ファイル I/O だけで叩ける。
- **ゲスト側ラッパーコマンド `XSVC.X`**（Human68k 用小ツール）：
  - 例：`XSVC host.convert_image --in A:\DATA.BIN --out A:\OUT.PIC`
  - 内部で `XNRSVC` へ要求を送り、終了コードと標準出力へ結果を返す。
- **権限境界**：`XNRSVC` 経由の要求もすべて `xnr-hub` の `Router` と `Policy` を通るため、ゲストが環境ポリシーを越えることはできない。基準プロファイル（`x68k-10mhz-base`）では `XNRSVC` を無効化し、M0 互換を 100% 保つ。

---

## 6. MicroPython 共通マクロ基盤（`mpy-worker`）

### 6.1 構成と隔離

- 構想 8.2 の暫定決定どおり、**独立した別プロセス `mpy-worker`** として配置する。
- **専用ビルド構成**：標準 MicroPython（unix/windows ポート）から `os` / `uos` / `socket` / `usocket` / `ffi` / `uctypes` / `machine` / ファイル直接 I/O（組み込み `open`）をビルド時および起動時初期化で無効化し、ホスト資源への唯一の出口として組み込みモジュール `xnr_service`（`service.call`, `job.wait`, `job.cancel`, `log`）のみを注入する。
- **ステートレス実行**：1 回のマクロ呼び出しごとに新規のグローバル辞書（namespace）で実行し、呼び出し間の暗黙のグローバル状態共有を禁止する。状態保持が必要な場合は `host.artifact.*` や明示的 KV サービスを使う。
- **タイムアウトと強制終了**：`limits.macro_timeout_seconds`（ジョブ待機時間を除く CPU 実行時間）を超えた場合、`xnr-hub` が `mpy-worker` を強制終了して再起動し、呼び出し元へタイムアウトエラーを返す（T-10, T-13）。ホスト本体と稼働中の各 `xnr worker` には一切影響しない。

### 6.2 並列性と非ブロッキング

- 初期（Phase 1〜2）は `mpy-worker` を 1 プロセスとし、マクロの Python 実行を直列化する。
- マクロが `job.wait` を呼んでいる間も、`xnr-hub` 自体は非同期 I/O（またはマルチスレッド）で動き続けるため、他 VM の制御・状態照会・キャンセル・マクロを経由しない MCP 呼び出しは一切ブロックされない（T-13）。

---

## 7. MCP 動的拡張と承認ライフサイクル

### 7.1 正規経路（固定ツール）と動的公開

- **正規経路（常に固定・MCP 2026-07-28 準拠のステートレス設計）**：
  - `vm.act`（毎回使うので、探さずに使えるようここに置く）
  - `service.search`（クエリ・種別・公開状態で検索）
  - `service.describe`（契約・入力スキーマ・版情報を取得）
  - `service.call`（`service_id`, `version`（省略時は最新 Published、試験時は明示指定で Trial 可）, `arguments`）
  - `job.status` / `job.wait` / `job.cancel`
  - `macro.register` / `macro.test` / `macro.promote_trial`
- **動的ツール公開（補助経路）**：
  - `Trial` または `Published` の合成サービスを、MCP の個別ツール（例：`macro.<name>`）としても一覧へ投影し、変更時に `notifications/tools/list_changed`（および 2026-07-28 版の `subscriptions/listen`）を送出する。
  - クライアントが動的更新に未対応でも、固定 3 ツール（`search`/`describe`/`call`）で全機能が動作する。

### 7.2 版ライフサイクルと人間主権の物理分離（P-10, T-14）

- 状態は `(service_id, version)` ごとに管理する：`Draft → Testing → Trial → Published → Disabled`。
- **物理分離による T-14 保証**：
  - `Published` への遷移（`promote_published`）を行うエンドポイントは **MCP サーバーにも `mpy-worker` にも `XNRSVC` にも一切公開しない**。
  - 正式公開は人間がローカルで叩く `xnr-hub approve <service_id> <version>` CLI または GUI の承認画面からのみ実行可能とし、承認時には「コード差分・依存サービスと版・試験結果・期待値の出所（LLM 自作か人間／既存実装基準か）」を提示して承認ログへ記録する。
  - ローカル UI（`xnr-hub ui`）は 127.0.0.1 で待ち受けるだけでは守れない（開いている他サイトも要求を送れる）ため、`Host`・`Origin` を照合し、`/api/` の全要求に起動ごとのトークン（`X-XNR-Token`）を求める。トークンは `ui` が表示する URL の `#token=` で渡す。MCP と CLI の呼び出しは承認できない別のトークンを使う（[hub-daemon-design.md](hub-daemon-design.md) 6.3）。契約中の名前は HTML として解釈しない。

---

## 8. 権限境界と OS レベル隔離

### 8.1 環境ポリシー正本（`env.yaml`）

- `env.yaml` は `xnr-hub` 起動時に読み取り専用で読み込み、実行環境内（VM・マクロ・MCP）からは書き込み不可とする（`workspace.root` の外側に配置）。
- ドライブ割付は起動時に `env.yaml` に記載された `workspace.root` 配下の相対パスのみ許可し、`xnr worker` 起動引数として固定する。実行中の割付追加・変更は拒否する（T-06）。

### 8.2 多層防御（Windows 初期ターゲット）

| レイヤー | 強制機構 | 対象 |
|---|---|---|
| L1：契約・ポリシー検査 | `xnr-hub` の `Policy` モジュール（`capabilities`, `limits`, `workspace.root` 検証） | 全サービス呼び出し |
| L2：VFS サンドボックス | 既存 `xnr-kernel/src/vfs.rs`（`..` 固定、リパースポイント拒否、Windows ハンドル保持） | 各 `xnr worker` の DOS ファイルアクセス |
| L3：OS プロセス隔離 | Windows **Job Object**（子プロセス一括終了 `KILL_ON_JOB_CLOSE`、メモリ・CPU 時間上限）＋ **Restricted Token / Low Integrity** | `xnr worker`, `mpy-worker` |
| L4：任意実行隔離（Phase 4） | 専用低権限ユーザーまたは Windows Sandbox / コンテナ / VM 隔離 | `host.build`（隔離検証完了まで公開禁止） |

- **プロンプトインジェクション対策**：ゲスト画面テキスト、ゲストファイル内容、標準出力などの外部データを MCP 応答へ含める際は、構造化フィールド（`untrusted_data: true`, `source: "vm:<id>"`）で明示的に区分し、承認・権限操作の根拠に使わない。

---

## 9. 仮想ハードウェア拡張プロファイル

| プロファイル ID | 位置づけ | 構成 |
|---|---|---|
| `x68k-10mhz-base`（基準） | 互換基準（T-01, T-09 の回帰対象） | 10 MHz、2 MB RAM、`DRIVES = 4`、標準画面（最大 768×512）、`XNRSVC` 無効 |
| `x68k-play-12mb` | 現行 XNR プレイ互換 | 10〜100 MHz、1〜12 MB RAM、`DRIVES = 4`、`XNRSVC` 無効 |
| `x68k-ext-lab`（拡張・Phase 6） | プラットフォーム実験用 | 可変クロック（10〜100 MHz）、拡張メモリ、`DRIVES` 拡張（最大 26）、`XNRSVC` 有効、将来的な拡張ディスプレイ（別アドレス空間の拡張フレームバッファ＋専用 IOCS/デバイス経由。既存 `$C00000`/`$E00000` の互換配置は変更しない） |

- 実行中変更の区分：クロック倍率（`--clock`）・入力デバイス接続は動的変更可、メモリ容量・ドライブ割付・拡張画面モードは停止・再起動を必須とする。

---

## 10. 永続化・観測・復旧

### 10.1 ディレクトリレイアウト（正本）

```text
<env_dir>/                  # workspace.root 外（環境内から書込不可）
  env.yaml                  # 環境権限ポリシー（人間が編集）
  registry/
    <service_id>/
      v1/
        contract.json       # サービス契約・入力スキーマ・版・公開状態
        macro.py            # MicroPython ソース（合成サービスの場合）
        test_report.json    # 検証結果・期待値の出所
        approval.json       # 人間による Published 承認記録
  instances/
    <vm_id>/
      profile.json          # プロファイル・ドライブ参照
      snapshots/            # keep! スナップショット
  logs/
    audit.jsonl             # 相関ID (correlation_id) 付き実行・変更・エラー記録
```

### 10.2 観測と復旧

- すべてのサービス呼び出し（ネストしたマクロ呼び出しを含む）に `correlation_id` と `parent_call_id` を伝播させ、どの LLM 要求 → マクロ → VM / ホストサービスが何を返したかを `audit.jsonl` で一意に追跡する。
- 既存 `xnr-observe`（`--trace`）を `vm.abi.trace` として接続し、HLE 境界の DOS/IOCS/FE 呼び出しをそのまま観測可能にする。
- 公開中の合成サービスに不具合が見つかった場合は `Disabled` へ切り替えるか、旧版（例：`v1`）をアクティブ版へ戻すだけで即時ロールバックできる。

---

## 11. 実装ロードマップと検証計画（XNR 向け具体化）

| フェーズ | 実装対象（クレート／ファイル） | 完了確認（構想 15 章 T-01〜T-14 対応） |
|---|---|---|
| **Phase 0：基準版固定** | 現行 XNR `6aa2450` へタグ `platform-base-v1` を付与。`tools/check.ps1` 合格をベースライン記録 | T-01 基準確立 |
| **Phase 1：最小の縦断（1VM）** | `crates/xnr-platform`、`crates/xnr-hub`、`xnr worker`、`mpy-worker` の最小実装。`env.vm.*`, `vm.*`, `job.*`, `macro.*`、固定 MCP ツール、永続化 | T-04, T-05, T-07, T-10, T-13, T-14 |
| **Phase 2：複数 VM・通信** | 複数 `xnr worker` 同時管理、`bus.*`、スナップショット分岐複製（`keep!`）、初期実証シナリオ（3 台の X68000 協調） | T-02, T-03, T-08（IPC 遅延・負荷実測） |
| **Phase 3：HLE 境界評価** | 同一タスク（例：ビルド→実行→エラー解析→画面取得）を **XNR HLE 境界（`vm.abi.trace`＋`XNRSVC`）** と **LLE（px68k/XEiJ）＋外付け連携** で比較 | **T-12（2.2 仮説の採否判定）** |
| **Phase 4：OS 隔離・ホスト連携** | Windows Job Object＋Restricted Token 適用、境界突破テスト一式、隔離確認後の `host.build` 公開 | **T-06（権限境界の反証試験）** |
| **Phase 5：動的 MCP・承認 UI** | MCP 2026-07-28 `subscriptions/listen`・動的ツール公開、`xnr-hub approve` CLI＋Windows GUI フォーム生成 | T-05, T-14 |
| **Phase 6：仮想ハード拡張** | `x68k-ext-lab` プロファイル（`DRIVES` 26 拡張、`XNRSVC`、拡張画面バッファ）と基準プロファイル回帰 | T-01, T-09 |
| **Phase 7：協調・進化実験** | 複数エージェント／分岐複製実験（UC-06, UC-08）および他環境アダプター移植試験（UC-09） | T-11、蓄積効果の定量比較 |

---

## 12. 次の判断事項（実装着手前に決めること）

1. **基準版の凍結**：現在の `HEAD`（`6aa2450`）を Phase 0 基準版（`platform-base-v1`）としてよいか。
2. **MicroPython 実行器の入手元（E-08）**：手元の PC 版 MicroPython 環境をそのまま `mpy-worker` の土台にするか、専用にソースから最小構成（`os`/`socket` 等を削った版）をビルドするか。
3. **Phase 1 の最初の一歩**：まずは `xnr worker`（既存 `xnr mcp` のマルチ VM 対応ワーカー化）と `crates/xnr-platform` のサービス契約定義から着手してよいか。
