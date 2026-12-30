# ADR-002: ライセンスと来歴

- 状態: 確定（2026-12-27 に成果物ライセンスを `GPL-3.0-or-later` として固定し、ルートへ `LICENSE` を配置）
- 日付: 2026-12-13（2026-12-27 更新）
- 出典: `third_party/manifest.toml`（W0.3-a）、仕様 LIC-001

## 決定

1. fmgen は XNR に取り込まない。readme.txt が「商用・シェアウェアには作者の事前合意」を要求しており、GPL の利用許諾と両立しない。オラクルが fmgen をリンクしていても、XNR 側はそのコードを移植しない。
2. v68 の `x68ksjis` サブモジュールはライセンス表示がないので取り込まない。v68 の `docs/` は puni の写しを含むので参照しない。
3. ~~v68 本体（GPL-3.0）のコードを取り込む場合、成果物全体は GPL-3.0 になる。取り込まない間は、run68x・C68K・Hatari CPU（いずれも GPL-2.0-or-later）と Musashi（MIT 系）の組み合わせで GPL-2.0-or-later を保てる。~~（2026-12-27 更新により下の `GPL-3.0-or-later` 固定へ改訂）
4. ~~現時点の移植方針（DOS/FE は run68x、v68 は比較と設計の参考）なら、成果物は GPL-2.0-or-later で足りる。~~（同上）

## 候補

| 候補 | 条件 |
|---|---|
| GPL-2.0-or-later | run68x、C68K、Hatari CPU、Musashi までに留める |
| GPL-3.0 | 上記に v68 本体を加える。v68 のソースヘッダに "or later" が無いファイルがあるため、or-later とは扱わない |

## 混在できない組合せ

| 組合せ | 理由 |
|---|---|
| fmgen と GPL の配布 | fmgen は商用利用に作者の合意を要求する。GPL はそれを許さない |
| GPL-2.0-only と GPL-3.0 | 両者が同じバイナリに入ると、どちらの条件も満たせない。run68（A03）は only の疑いがあるので使わず、run68x を使う |
| ライセンス表示のないコード（x68ksjis） | 出典が特定できないものは取り込まない（LIC-003） |

## 未固定

- Neetan は BSD-3-Clause と確認したが、ローカルにクローンがなくコミットを固定していない。取り込み前にコミットを台帳へ追記する。
- Goose の OPM は fmgen の条件に従うと書かれている。Goose の音源コードも XNR には取り込まない。

## 2026-12-27 更新（最終ライセンス固定）

- 成果物全体のライセンスを `GPL-3.0-or-later` に固定し、ワークスペースの `Cargo.toml`（`license = "GPL-3.0-or-later"`）とリポジトリ直下の GNU GPL v3.0 原文（[LICENSE](../../LICENSE)）および [THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md) で宣言する（Rust ワークスペースの慣例に従い、個別ソースファイルごとの SPDX ヘッダ付与は必須としない）。
- 直接リンクする外部クレート（`m68k` MIT、`ymfm-opm` BSD-3-Clause、ほか MIT / Apache-2.0 / Unlicense）および同梱フォント（PD / SIL OFL 1.1）はいずれも `GPL-3.0-or-later` と両立する。
- 当初 `px68k` / `fmgen` を参照した全 8 モジュールは `docs/clean-room-specs.md` から独立クリーンルーム再実装を完了し、[reports/license-audit.md](../../reports/license-audit.md) に監査結果を記録した。

## 2026-12-30 更新（来歴の訂正）

- 上の「全 8 モジュールは独立クリーンルーム再実装を完了」は取り消す。記録は独立性を裏付けておらず、`fdc.rs`、`rtc.rs`、`scsi.rs` は一覧から漏れていた。今の状態は [reports/license-audit.md](../../reports/license-audit.md) に書く。
- `GPL-3.0-or-later` は変えない。px68k、fmgen、XEiJ の非商用や無償配布の条件は、GPL のどの版とも両立しないため、版の変更では解決しない。
- 装置の規則には、[docs/device-sources.md](../device-sources.md) に公開資料の出典を付ける。
