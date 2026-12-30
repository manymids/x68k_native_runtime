# HLE利用サービスプラットフォーム 作業計画書（XNR基盤版）

- 作成日：2026-12-29
- 正本設計書：[hle-service-platform-design.md](hle-service-platform-design.md)
- 元構想：`hle_service_platform_concept_v0.2.md`（2026-12-28）
- 対象リポジトリ：`E:\x68k_native_runtime`
- Blackboard Plan ID：`xnr_hle_platform`（`project_id`: `x68k_native_runtime`）

---

## 1. 進め方の原則

1. **既存 XNR の非破壊**：基準版（`6aa2450` / タグ `platform-base-v1`）および `tools/check.ps1` の品質ゲートを維持し、既存 10 クレートへの改修は最小限（`xnr worker` 等）に留める。
2. **縦断優先・依存順守**：Phase 0（基準版固定）→ Phase 1（1VM 縦断＋契約固定）→ Phase 2（複数 VM・通信・3 台実証）→ Phase 3（HLE 境界の T-12 比較評価）→ Phase 4（OS 隔離と `host.build`）→ Phase 5（動的 MCP・承認 UI）→ Phase 6（仮想ハード拡張）→ Phase 7（協調・進化実験）の順に DAG 依存で進める。
3. **独立レビュー**：各フェーズの主要実装タスクは、コミット番号・再現コマンド・実測結果を記録したうえで独立レビュー（`Reviewer`）を経て完了とする。正式公開・受入の最終判断は人間が行う。

---

## 2. タスク一覧（Blackboard `xnr_hle_platform` 登録内容）

### Phase 0：基準版の固定と流用資産の棚卸し

| Task ID | Role | 依存 | 内容と完了条件 |
|---|---|---|---|
| `hp0_baseline` | Implementer | — | 現行 XNR（`6aa2450`）へ基準版タグ `platform-base-v1` を付与し、`tools/check.ps1` フル完走結果と既存資産（`xnr describe/invoke`, `xnr mcp`, `vfs.rs`, `keep!`, PC 版 MicroPython 流用候補 E-08 の採否）を `reports/hp0-baseline.md` に記録する（T-01 基準確立）。 |

### Phase 1：最小の縦断（1VM・共通契約・MicroPython・固定 MCP・永続化）

| Task ID | Role | 依存 | 内容と完了条件 |
|---|---|---|---|
| `hp1_contract` | Architect | `hp0_baseline` | `crates/xnr-platform` を新設し、統一サービス契約（`ServiceContract`, `vm_id` 必須, `job_id`, `clock: real\|virtual`, `Draft/Testing/Trial/Published/Disabled` 版状態機械, `env.yaml` スキーマ, `correlation_id` 監査ログ）の型定義と JSON Schema（`spec/platform/`）を確定する。 |
| `hp1_worker` | Implementer | `hp1_contract` | `crates/xnr-cli` に `xnr worker` サブコマンドを追加し、1 台の XNR インスタンスを JSON-RPC over stdio で制御可能にする（`vm.app.run`, `vm.step`, `vm.run_frames`, `vm.wait_until`, `vm.screen.capture`, `vm.console.read`, `vm.input.*`, `vm.file.*`, `vm.state.save/load`, `vm.abi.trace/coverage`）。全応答に `vm_virtual_cycles` と `vm_frame` を付与する。 |
| `hp1_mpy` | Implementer | `hp1_contract` | 別プロセス MicroPython 実行器 `mpy-worker`（`os`/`socket`/`open` 等の危険機能を除去し、`xnr_service` RPC ブリッジのみ提供）と、`xnr-platform` 側のワーカー管理（呼出ごとの名前空間初期化・実時間タイムアウト強制終了＋自動再起動）を実装する（T-10, T-13 基礎）。 |
| `hp1_hub_mcp` | Implementer | `hp1_worker`, `hp1_mpy` | `crates/xnr-hub` バイナリを新設し、共通サービスルーター、ディレクトリ正本レジストリ（`registry/<id>/v<n>/`）、ジョブ管理、環境ポリシー検査、固定正規 MCP ツール（`service.search/describe/call`, `job.*`, `macro.register/test/promote_trial`）、人間用 CLI（`xnr-hub approve` を含む、MCP からは `Published` 不可）を統合する。1 台 VM でマクロ登録→試験→承認→再起動後再利用まで貫通確認する（T-04, T-05, T-07, T-14）。 |
| `hp1_review` | Reviewer | `hp1_hub_mcp` | Phase 1 の独立レビューを実施し、T-01（基準版回帰）・T-04・T-05・T-07・T-10・T-13・T-14 の実測結果を `reports/hp1-review.md` に記録する。 |

### Phase 2：複数 VM・VM 間通信・3 台実証シナリオ

| Task ID | Role | 依存 | 内容と完了条件 |
|---|---|---|---|
| `hp2_multi_vm` | Implementer | `hp1_review` | `xnr-hub` の `InstanceManager` で複数 `xnr worker` の同時起動・独立作業フォルダ割付・異常終了隔離・停止複製および `keep!` スナップショット分岐複製（`env.vm.clone`）と、ホスト内メッセージバス（`bus.publish/receive`）を実装する。Phase 1 のサービス契約を変更しない（T-02, T-03）。 |
| `hp2_demo_3vm` | Implementer | `hp2_multi_vm` | 構想 13.1 の初期実証シナリオ（3 台の X68000 A/B/C によるデータ作成→ホスト変換→描画→表示を 1 つの MicroPython マクロへ統合し、人間と LLM で同一サービスを実行・再起動後再利用）を自動試験化し、1VM=1プロセスの IPC 遅延・スループット・負荷を測定して `reports/hp2-ipc-bench.md` に記録する（T-02, T-03, T-08）。 |
| `hp2_review` | Reviewer | `hp2_demo_3vm` | Phase 2 の独立レビューを実施し、複数 VM 独立性・障害隔離・IPC 性能（T-02, T-03, T-08）と同一プロセス統合要否の評価を `reports/hp2-review.md` に記録する。 |

### Phase 3：HLE 境界の利用価値評価（T-12）

| Task ID | Role | 依存 | 内容と完了条件 |
|---|---|---|---|
| `hp3_hle_eval` | Implementer | `hp2_review` | ゲスト側入口（仮想デバイス `XNRSVC`＋`XSVC.X`）の最小試作を行い、同一タスクを「XNR の HLE 境界経由（`vm.abi.trace`＋`XNRSVC`）」と「LLE（px68k/XEiJ）＋外付け連携」で実施し、実装量・取得できる意味情報・障害原因特定速度を比較して `reports/hp3-hle-t12.md` に記録する（T-12：構想 2.2 仮説の検証）。 |

### Phase 4：OS レベル隔離とホストサービス拡張

| Task ID | Role | 依存 | 内容と完了条件 |
|---|---|---|---|
| `hp4_os_sandbox` | Implementer | `hp2_review` | `xnr-hub` の子プロセス起動層へ Windows Job Object（`KILL_ON_JOB_CLOSE`・メモリ／CPU 上限）および Restricted Token / Low Integrity 隔離を実装し、許可外ファイル・割付外脱出・リパースポイント・割付変更・未許可プロセス・外部通信・権限昇格の反証テスト一式（T-06）を整備する。 |
| `hp4_host_build` | Implementer | `hp4_os_sandbox` | OS 隔離下での `host.build` サービスを実装し、ビルドスクリプト経由の任意コード実行が `workspace.root` 外・環境ポリシー外へ波及しないことを T-06 で確認する。外部データの `untrusted_data` 出所タグ付与も実装する。 |
| `hp4_review` | Reviewer | `hp4_host_build` | Phase 4 の独立セキュリティレビュー（T-06 全項目の反証確認）を実施し、`reports/hp4-security-review.md` に記録する。 |

### Phase 5：動的 MCP 公開（2026-07-28 準拠）と承認 UI

| Task ID | Role | 依存 | 内容と完了条件 |
|---|---|---|---|
| `hp5_dynamic_mcp` | Implementer | `hp4_review` | `xnr-hub` の MCP ゲートウェイへ動的ツール公開（`notifications/tools/list_changed` および MCP 2026-07-28 `subscriptions/listen`）・版ロールバック・無効化後再検証を実装し、実クライアントでの動的更新と固定ツール併用を検証する（T-05, T-14）。 |
| `hp5_gui_approve` | Implementer | `hp5_dynamic_mcp` | Windows GUI（または専用管理画面）に複数 VM 切替・サービス契約からの操作フォーム自動生成・`Trial → Published` 人間承認画面（差分・試験結果・期待値の出所表示）を追加する（Q-10）。 |

### Phase 6：仮想ハードウェア拡張プロファイル

| Task ID | Role | 依存 | 内容と完了条件 |
|---|---|---|---|
| `hp6_ext_hw` | Implementer | `hp3_hle_eval`, `hp4_review` | 基準プロファイル（`x68k-10mhz-base`）と分離した拡張プロファイル（`x68k-ext-lab`：`DRIVES` 26 拡張、`XNRSVC` 有効、拡張フレームバッファ／拡張解像度実験）を実装し、基準プロファイル向け回帰試験（`tools/check.ps1`・M0 照合）へ一切影響が無いことを確認する（T-01, T-09）。 |

### Phase 7：協調・進化実験と可搬性検証

| Task ID | Role | 依存 | 内容と完了条件 |
|---|---|---|---|
| `hp7_evolution_exp` | Implementer | `hp5_gui_approve`, `hp6_ext_hw` | 事前に定めた定量指標（再利用回数・手順数・失敗率・人間の修正量）でマクロ蓄積あり／なし比較、分岐複製実験（UC-08）、および別実行環境アダプターでのマクロ再利用試験（T-11 / UC-09）を実施し、`reports/hp7-evolution.md` にまとめる。 |

---

## 3. 検証 ID（T-01〜T-14）とタスクの対応表

| 検証 ID | 対応タスク |
|---|---|
| T-01（既存互換維持） | `hp0_baseline`, `hp1_review`, `hp6_ext_hw` |
| T-02（複数 VM 独立性） | `hp2_multi_vm`, `hp2_demo_3vm`, `hp2_review` |
| T-03（共通マクロ協調） | `hp2_multi_vm`, `hp2_demo_3vm`, `hp2_review` |
| T-04（入口共有） | `hp1_hub_mcp`, `hp1_review` |
| T-05（動的登録） | `hp1_hub_mcp`, `hp5_dynamic_mcp` |
| T-06（権限境界） | `hp4_os_sandbox`, `hp4_host_build`, `hp4_review` |
| T-07（資産蓄積・再起動復元） | `hp1_hub_mcp`, `hp1_review` |
| T-08（1VM=1プロセス IPC 実用性） | `hp2_demo_3vm`, `hp2_review` |
| T-09（拡張と基準の非干渉） | `hp6_ext_hw` |
| T-10（失敗観測・復旧） | `hp1_mpy`, `hp1_review` |
| T-11（マクロ可搬性） | `hp7_evolution_exp` |
| T-12（HLE 境界の優位性評価） | `hp3_hle_eval` |
| T-13（非ブロッキング待機・強制終了） | `hp1_mpy`, `hp1_review` |
| T-14（未承認の正式公開防止） | `hp1_hub_mcp`, `hp1_review`, `hp5_dynamic_mcp` |
