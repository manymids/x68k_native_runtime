# 別エージェントのレビューのゲスト（2026-12-18）

W4.1〜W4.3 のレビュー（`reports/p4-review.md`）で作られたものである。`g1.c` だけは、M3 が意図して断る操作を除いた。`cmp.py M0 M3 ソース` は、違う値を、それを記録した呼出しと並べて示す。

ビルド（`M` は m68k-xelf の bin）：`g1` と `g7` は `gcc -m68000 -O1 -w -o gN.x gN.c execcall.S`、`g3`、`g4`、`g5` は `execcall.S` の代わりに `incl.S`。子の `kid.x` は `gcc -m68000 -O1 -w -fno-builtin -nostartfiles -nostdlib -o kid.x kid.c -lgcc`。マーカーは `AGR1` のように番号が付く。

`h1`〜`h4` は 2 回目の確認で作られた。`h3` だけが `incl.S` を使う。マーカーは `AHR1` の形である。除いたものは各ファイルの `main` の前に書いた。
