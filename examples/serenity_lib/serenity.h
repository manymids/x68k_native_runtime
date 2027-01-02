/*
 * serenity: Olivia(3D)と Sylvia(スプライト)を一緒に使うためのライブラリ
 *
 * 座標は 16.16 固定小数(SR_FIX)。+X が右、+Y が下、+Z が奥。
 * 角度は 65536 で一周。yaw は右、pitch は上、roll は右への傾きが正。
 * 色は SR_RGB(0-31, 0-31, 0-31)。
 */
#ifndef SERENITY_H
#define SERENITY_H

#define SR_FIX(n) ((long)(n) * 65536)
#define SR_RGB(r, g, b) ((unsigned short)((r) << 11 | (g) << 6 | (b)))
#define SR_DEG(d) ((int)((long)(d) * 65536 / 360))

/* ---- はじめと終わり ---------------------------------------------------- */
enum { SR_OK = 0, SR_NO_ENGINE = -1, SR_BUSY = -2, SR_BAD = -3, SR_FULL = -4 };

/* size は 256 か 512(画面の一辺)。スーパーバイザモードに入り、画面を切り替える。
   拡張がなければ何も変えずに SR_NO_ENGINE を返す */
int sr_open(int size);
int sr_open_sprites(int size); /* Sylvia だけを使う。3D の関数は何もしないか SR_BAD */
void sr_close(void);

/* 1コマは sr_begin から sr_end まで。sr_end は垂直帰線を待って、両方を同時に出す */
void sr_begin(void);
void sr_end(void);
void sr_wait(int on); /* 0 なら sr_end で垂直帰線を待たない。計測用 */

struct sr_stats {
    int fps10;            /* コマ/秒の10倍。約1秒ごとに更新 */
    unsigned long late;   /* 垂直帰線を逃した回数の合計 */
    int polygons;         /* 画面に出ているコマの多角形の数 */
    int models, culled;   /* 直前のコマで描いた数と、画面の外なので省いた数 */
    int sprites, dropped; /* 直前のコマのスプライトの数と、256 を超えて捨てた数 */
    int overflow;         /* 多角形が 2048 に達した */
};
extern struct sr_stats sr_stats;
extern volatile unsigned long sr_vblanks;

/* ---- 計算 ------------------------------------------------------------- */
long sr_sin(int angle); /* Q14: 16384 が 1.0 */
long sr_cos(int angle);
int sr_angle(long x, long z); /* (x,z) へ向く yaw */
int sr_random(int below);     /* 0 以上 below 未満(32767 まで) */
/* 向きを Q14 の行列にする。列が右、下、前。物に付いた点の位置を求めるときに使う */
void sr_rotation(long matrix[3][3], int yaw, int pitch, int roll);

/* ---- 視点と光 ---------------------------------------------------------- */
/* sr_lens、sr_camera、sr_draw の順に呼ぶ。
   焦点距離(ドット)。Olivia の上限 255 を超えても自動で補う。near は 1 以上 */
void sr_lens(int focal, int near);
void sr_camera(long x, long y, long z, int yaw, int pitch, int roll);
/* 自分から back だけ後ろ、up だけ上から、(x,y,z) を見る */
void sr_camera_behind(long x, long y, long z, int yaw, int pitch, int roll, int back, int up);

/* 3D の点を画面の位置に直す。sr_camera の後ならいつでも呼べる。depth は近いほど大きく、0 は視点の後ろ */
struct sr_point { long x, y, z; };
struct sr_dot { short x, y; unsigned short depth; };
int sr_project(const struct sr_point *points, struct sr_dot *dots, int count);

/* 光の来る方向(水平の向きと高さ)。ambient は影の明るさ 0-255 */
void sr_sun(int yaw, int height, int ambient);
/* near から far にかけて color にかすむ。far より遠いモデルは描かない */
void sr_fog(unsigned short color, int near, int far);

/* ---- 立体を作る(sr_open の後で) ---------------------------------------- */
int sr_model_begin(int vertices, int faces); /* それぞれ最大 1024 */
int sr_vertex(int x, int y, int z);          /* 頂点の番号を返す */
/* 四角形。d に -1 を渡すと三角形。(x,y,z) を内側として、表の向きは自動で決まる */
void sr_face(int a, int b, int c, int d, unsigned short color, int x, int y, int z);
void sr_face_glow(int a, int b, int c, int d, unsigned short color, int x, int y, int z); /* 影なし */
void sr_box(int x0, int y0, int z0, int x1, int y1, int z1, unsigned short side, unsigned short top);
void sr_ball(int x, int y, int z, int radius, int parts, unsigned short a, unsigned short b);
void sr_floor(int size, int parts, unsigned short a, unsigned short b); /* 市松の床 */
/* 円柱や機体の胴。z, x, y, 横半径, 縦半径 の並びを count 個 */
/* ふたのない筒。はじめの頂点の番号を返す(断面 i の k 番目は 返り値 + i * sides + k) */
int sr_tube(const short (*sections)[5], int count, int sides, unsigned short up, unsigned short down);
/* 両端をふさいだもの */
void sr_loft(const short (*sections)[5], int count, int sides, unsigned short up, unsigned short down);
int sr_model_end(int id, int both_sides); /* id は 0-127。SR_OK か SR_BAD */
void sr_model_free(int id);

/* ---- 立体を描く -------------------------------------------------------- */
enum { SR_ADD = 1, SR_WIRE = 2, SR_ALWAYS = 4 /* 画面の外でも省かない。sr_visible で調べた後に付けると速い */ };
struct sr_object {
    long x, y, z;
    int yaw, pitch, roll;
    unsigned short scale; /* 8.8。0 は等倍 */
    unsigned short color; /* 0 はモデルの色のまま */
    unsigned char alpha;  /* 0 は不透明 */
    unsigned char flags;
    int spin; /* 自分の Y 軸での回転。傾ける前に回す(惑星、車輪など) */
};
/* 呼ぶ順は自由。不透明は近い順、半透明は遠い順に並べ直して描く。1コマ 256 個まで */
int sr_draw(int model, long x, long y, long z, int yaw);
int sr_draw_object(int model, const struct sr_object *object);
/* 画面に入るなら奥行き(世界の単位。原点が視点の後ろなら負)、入らなければ SR_HIDDEN */
#define SR_HIDDEN (-0x7FFFFFFFL)
long sr_visible(int model, const struct sr_object *object);

/* 画面の座標で置く四角形。depth は sr_dot の値で、立体に隠れる。0 なら空のすぐ手前。
   0 のものは 16 個、ほかは 64 個まで */
int sr_shape(const short x[4], const short y[4], unsigned short color, int alpha, unsigned short depth);

/* 空。視点の傾きに合わせ、地平線から上へ3色でぼかす */
void sr_sky(unsigned short horizon, unsigned short middle, unsigned short top);
/* 地平線から上へ、tall ドットずつの色。32 色まで。最後の色は上の端まで続く */
void sr_sky_bands(const unsigned short *colors, int count, int tall);
/* 背景を塗る色。負なら塗らず、標準の画面が透けて見える */
void sr_background(long color);

/* ---- スプライト -------------------------------------------------------- */
/* id は 1-31 と 96-255(32-95 は文字が使う)。pixels は RGB565、0 が透明 */
int sr_image(int id, int width, int height, const unsigned short *pixels);
int sr_image_glow(int id, int side, unsigned short color); /* 光の玉を作る。side は 64 まで */
void sr_layer(int layer); /* 大きいほど手前。はじめは 200、3Dの中のものは 100 */
/* 中心が (x,y)。scale は 8.8 */
int sr_sprite(int id, int x, int y);
int sr_sprite_ex(int id, int x, int y, int scale_x, int scale_y, int angle, int alpha, int add);
/* たくさん出すときは、配列にしてまとめて渡すと 1 枚ずつ呼ぶより速い。描けた数を返す */
struct sr_item {
    short x, y;           /* 中心 */
    unsigned short scale; /* 8.8。0 は等倍 */
    unsigned short angle;
    unsigned char image;
    unsigned char alpha;  /* 0 は不透明 */
};
int sr_sprites(const struct sr_item *items, int count, int add);
int sr_text(int x, int y, unsigned short color, const char *text); /* ' ' から '_' まで */

/* ---- 3D の中のスプライト ------------------------------------------------ */
/* 3D の位置に、size(世界の単位、16.16)の大きさで置く。遠いほど小さく、かすむ。
   位置の変換は sr_end でまとめて行う。1コマ 512 個まで */
int sr_billboard(int id, long x, long y, long z, long size, int alpha, int add);
/* この球の後ろにあるビルボードを隠す。Sylvia に奥行きはないので、これで補う。8個まで */
int sr_hide_behind(long x, long y, long z, int radius);

#endif
