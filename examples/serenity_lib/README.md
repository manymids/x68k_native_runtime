# serenity — Olivia と Sylvia を一緒に使う C ライブラリ

3D(Olivia)とスプライト(Sylvia)を、レジスタに触らずに使うためのライブラリです。関数と引数の説明は [serenity.h](serenity.h) にあります。

## ビルドと実行

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1 -Run
```

`build` にできるもの:

| ファイル | 内容 |
|---|---|
| `libserenity.a` | どの CPU でも動くライブラリ |
| `libserenity020.a` | 68020 以上用。速い |
| `SAMPLE.X` / `SAMPLE020.X` | サンプル。左右で回る、上下で高さ、ESC で終了 |
| `CHECK.X` / `CHECK020.X` | 自己診断 |

実行には `--ext sylvia,olivia` が要ります。

## いちばん短い例

```c
#include <x68k/iocs.h>
#include "serenity.h"

int main(void)
{
    int turn = 0;

    if (sr_open(512) != SR_OK) return 1;

    sr_model_begin(8, 6);                       /* 頂点と面の数 */
    sr_box(-20, -20, -20, 20, 20, 20, SR_RGB(28, 10, 6), SR_RGB(31, 24, 8));
    sr_model_end(0, 0);                         /* 0 番に登録 */
    sr_image_glow(1, 32, SR_RGB(8, 20, 31));    /* 光の玉を 1 番に登録 */

    while (!(_iocs_bitsns(0) & 0x02)) {         /* ESC まで */
        turn += 300;
        sr_begin();
        sr_camera(0, SR_FIX(-60), SR_FIX(-160), 0, SR_DEG(-20), 0);
        sr_draw(0, 0, 0, 0, turn);
        sr_billboard(1, sr_sin(turn) * 50 * 4, 0, sr_cos(turn) * 50 * 4, SR_FIX(20), 255, 1);
        sr_text(8, 8, SR_RGB(31, 31, 31), "HELLO");
        sr_end();
    }
    sr_close();
    return 0;
}
```

`m68k-xelf-gcc -O2 -o HELLO.X hello.c -Lbuild -lserenity -lx68kiocs -lx68kdos`
(68020 以上だけでよければ `-m68020 -msoft-float` と `-lserenity020`)

## ライブラリが引き受けること

- **描く順:** 不透明なものは近い順、半透明は遠い順に並べ直します。呼ぶ順は自由です。
- **省略:** 画面の外と、かすみの向こうの立体は送りません。
- **面の向き:** 内側の点を渡せば、表になるように頂点の順を直します。
- **広い世界:** 視点からの差で計算するので、原点から遠くてもあふれません。視点から見て ±32767 までです。
- **望遠:** Olivia の焦点距離の上限 255 を、行列で補います。
- **3D とスプライトの合わせ:** ビルボードは位置の変換をまとめて Olivia に任せ、遠さに合わせて縮め、かすませます。
- **同時の表示:** 3D とスプライトを同じ垂直帰線で切り替えます。
- **拡張の有無:** なければ画面を変えずに `SR_NO_ENGINE` を返します。

## 速く動かすには

- スプライトをたくさん出すときは、`sr_sprite` を1枚ずつ呼ばず、`sr_sprites` に配列で渡します。256 枚を動かして回す時間(XNR で計測。動きの計算を含む):

| CPU | `sr_sprite_ex` を 256 回 | `sr_sprites` を 1 回 |
|---|---|---|
| 68030・25MHz | 6.0 ms | 3.2 ms |
| 68000・10MHz | 37.8 ms | 19.1 ms |

- 1コマは 18.0 ms です。間に合わないと、次の帰線まで待つので半分の速さになります。`sr_stats.late` で分かります。
- 自分で計算した点は `sr_project` でまとめて画面の位置に直します。

## 使っている例

- [sample/sample.c](sample/sample.c): 灯台の島
- [../flight_demo](../flight_demo): 戦闘機。地形、多色の空、影、翼端の雲、計器
- [../city_drive](../city_drive): 夕暮れの街を走る車。建物の後ろの光を消す見通し判定、加算の路面、映りこみ
- [../serenity_demo](../serenity_demo): 惑星と輪。標準の画面を背景に使う
- [../sylvia_demo](../sylvia_demo): Sylvia だけ(`sr_open_sprites`)。大量のスプライトと計測

## 限界

- 1コマに多角形 2048、立体 256 個、スプライト 256 枚まで。超えたことは `sr_stats` で分かります。
- スプライトは必ず 3D の手前に出ます。立体の後ろに隠すには `sr_hide_behind` で球を指定します。大まかな判定で、縁では一度に消えます。
- 面は単色です。
- `sr_text` の色を変えると、文字を作り直すので時間がかかります。1コマの中では1色だけ使ってください。
- `sr_open` から `sr_close` まではスーパーバイザモードです。途中で `exit` せず、必ず `sr_close` を呼んでください。
- 垂直帰線の割り込み(`_iocs_vdispst`)を使います。ほかで使っていると `SR_BUSY` を返します。
