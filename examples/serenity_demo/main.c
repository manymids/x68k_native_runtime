/*
 * Olivia(3D)と Sylvia(スプライト)を一緒に使うデモ(serenity ライブラリを使用)
 * X68030 Serenity 拡張が必要(xnr: --ext sylvia,olivia)
 *
 *   左右: 視点を回す   上下: 近づく・離れる
 *   SPACE: 両方 / Olivia だけ / Sylvia だけ   ESC: 終了
 *
 * 画面の重なり(奥から):
 *   標準のグラフィックと文字(空、星、表示) -> Olivia(惑星、輪、箱、床)
 *   -> Sylvia(光の粒)
 *
 * 光の粒は 3D の位置を持つビルボード。惑星の後ろに入ると隠れる。
 */
#include <stdio.h>
#include <x68k/iocs.h>
#include "serenity.h"

#define GRB(r, g, b) ((g) << 11 | (r) << 6 | (b) << 1)
#define PLANET_R 48
#define GLOWS 128
#define BOXES 8
#define HORIZON 128

enum { PLANET, RING, BOX, FLOOR };
enum { GLOW = 1, GLOW_COLORS = 4 };

/* ---- 準備 ------------------------------------------------------------ */
static void make_ring(void)
{
    enum { AROUND = 24, TUBE = 6, MAJOR = 76, MINOR = 6 };
    int a, t;

    sr_model_begin(AROUND * TUBE, AROUND * TUBE);
    for (a = 0; a < AROUND; a++)
        for (t = 0; t < TUBE; t++) {
            long w = MAJOR + (sr_cos(t * 65536 / TUBE) * MINOR >> 14);
            sr_vertex(w * sr_cos(a * 65536 / AROUND) >> 14, sr_sin(t * 65536 / TUBE) * MINOR >> 14,
                      w * sr_sin(a * 65536 / AROUND) >> 14);
        }
    for (a = 0; a < AROUND; a++)
        for (t = 0; t < TUBE; t++) {
            int a2 = (a + 1) % AROUND, t2 = (t + 1) % TUBE, middle = (a * 2 + 1) * 32768 / AROUND;
            sr_face(a * TUBE + t, a * TUBE + t2, a2 * TUBE + t2, a2 * TUBE + t,
                    a & 2 ? SR_RGB(31, 22, 4) : SR_RGB(31, 13, 4),
                    MAJOR * sr_cos(middle) >> 14, 0, MAJOR * sr_sin(middle) >> 14);
        }
    sr_model_end(RING, 0);
}

static void make_floor(void) /* 自分で光る市松。下からも見える */
{
    enum { N = 12, TILE = 48 };
    int x, z;

    sr_model_begin((N + 1) * (N + 1), N * N);
    for (z = 0; z <= N; z++)
        for (x = 0; x <= N; x++) sr_vertex((x - N / 2) * TILE, 0, (z - N / 2) * TILE);
    for (z = 0; z < N; z++)
        for (x = 0; x < N; x++) {
            int a = z * (N + 1) + x;
            sr_face_glow(a, a + 1, a + N + 2, a + N + 1,
                         (x + z) & 1 ? SR_RGB(8, 6, 20) : SR_RGB(20, 14, 31), 0, 1000, 0);
        }
    sr_model_end(FLOOR, 1);
}

static void make_things(void)
{
    static const unsigned short tint[GLOW_COLORS] = {
        SR_RGB(31, 15, 7), SR_RGB(7, 23, 31), SR_RGB(31, 7, 23), SR_RGB(15, 31, 7) };
    int i;

    sr_model_begin(9 * 16, 8 * 16);
    sr_ball(0, 0, 0, PLANET_R, 16, SR_RGB(28, 30, 31), SR_RGB(4, 20, 31));
    sr_model_end(PLANET, 0);
    make_ring();
    sr_model_begin(8, 6);
    sr_box(-8, -8, -8, 8, 8, 8, SR_RGB(31, 31, 31), SR_RGB(31, 31, 31));
    sr_model_end(BOX, 0);
    make_floor();
    for (i = 0; i < GLOW_COLORS; i++) sr_image_glow(GLOW + i, 16, tint[i]);
}

/* 空の色。下へ行くほど明るく、地平線でかすみの色になる */
static void sky_color(int y, int *r, int *g, int *b)
{
    if (y > HORIZON) y = HORIZON;
    *r = 1 + y * 14 / HORIZON;
    *g = 1 + y * 6 / HORIZON;
    *b = 6 + y * 14 / HORIZON;
}

/* 標準のグラフィック画面に空と星を描く。3D を塗りつぶさないので透けて見える */
static void make_sky(void)
{
    volatile unsigned short *line = (volatile unsigned short *)0xC00000;
    int i, x, y, r, g, b;

    _iocs_g_clr_on();
    for (i = 0; i <= 64; i++) {
        sky_color(i * 2, &r, &g, &b);
        _iocs_gpalet(i + 1, GRB(r, g, b));
    }
    _iocs_gpalet(70, GRB(31, 31, 31));
    _iocs_gpalet(71, GRB(18, 18, 24));
    for (y = 0; y < 256; y++, line += 512)
        for (x = 0; x < 256; x++) line[x] = (y > HORIZON ? HORIZON : y) / 2 + 1;
    line = (volatile unsigned short *)0xC00000;
    for (i = 0; i < 90; i++) line[(long)sr_random(110) * 512 + sr_random(256)] = 70 + (i & 1);
    sky_color(HORIZON, &r, &g, &b);
    sr_fog(SR_RGB(r, g, b), 220, 520);
    sr_background(-1);
}

/* ---- 1コマ ------------------------------------------------------------ */
static void draw_solids(int t)
{
    static const unsigned short color[4] = {
        SR_RGB(31, 8, 10), SR_RGB(10, 30, 12), SR_RGB(31, 10, 28), SR_RGB(12, 15, 31) };
    struct sr_object planet = { .roll = 0x0C00, .spin = t * 128 };
    struct sr_object ring = { .pitch = 0x1000 + (sr_sin(t * 128) >> 3), .roll = t * 200 };
    int i;

    sr_draw(FLOOR, 0, SR_FIX(100), 0, 0);
    sr_draw_object(PLANET, &planet);
    sr_draw_object(RING, &ring);
    for (i = 0; i < BOXES; i++) {
        int a = t * 128 + i * 8192;
        struct sr_object box = {
            .x = sr_cos(a) * 130 * 4, .y = SR_FIX(50) + sr_sin(t * 512 + i * 8192) * 24 * 4,
            .z = sr_sin(a) * 130 * 4, .yaw = t * 400 + i * 8192, .pitch = t * 300, .color = color[i & 3] };
        sr_draw_object(BOX, &box);
    }
}

static void draw_glows(int t) /* 2本の帯が惑星のまわりを回る */
{
    int i;

    sr_hide_behind(0, 0, 0, PLANET_R);
    for (i = 0; i < GLOWS; i++) {
        int band = i & 1 ? 32768 : 0, a = i * 512 + t * 256 + band;
        int radius = 88 + (i * 13 & 31), high = 28 + (i * 7 & 31); /* 帯に幅を持たせる */
        sr_billboard(GLOW + i % GLOW_COLORS, sr_cos(a) * (radius * 4),
                     sr_sin(i * 1536 + t * 256 + band) * (high * 4), sr_sin(a) * (radius * 4),
                     SR_FIX(11), 255, 1);
    }
}

int main(void)
{
    static const char *const names[3] = { "OLIVIA+SYLVIA", "OLIVIA", "SYLVIA" };
    int t = 0, yaw = 0, distance = 260, layers = 0, before = 1, result = sr_open(256);

    if (result != SR_OK) {
        printf(result == SR_NO_ENGINE ? "Sylvia and Olivia are needed (xnr: --ext sylvia,olivia)\n"
                                      : "cannot start\n");
        return 1;
    }
    make_things();
    make_sky();
    sr_lens(220, 16);

    while (!(_iocs_bitsns(0) & 0x02)) {
        int keys = _iocs_bitsns(7), space = _iocs_bitsns(6) & 0x20;

        yaw += keys & 0x08 ? -512 : keys & 0x20 ? 512 : 128;
        if (keys & 0x10 && distance > 170) distance -= 2;
        if (keys & 0x40 && distance < 360) distance += 2;
        if (space && !before) layers = (layers + 1) % 3;
        before = space;

        sr_begin();
        sr_camera_behind(0, SR_FIX(-9), 0, yaw, -(short)sr_angle(40, distance), 0, distance, 0);
        sr_sun(yaw + SR_DEG(216), SR_DEG(33), 70); /* いつも左上の手前から照らす */
        if (layers != 2) draw_solids(t);
        if (layers != 1) draw_glows(t);
        sr_end();
        if (++t % 55 == 0) {
            char line[40];
            sprintf(line, "%-13s %4dPOLY %2d.%dFPS", names[layers], sr_stats.polygons,
                    sr_stats.fps10 / 10, sr_stats.fps10 % 10);
            _iocs_b_putmes(3, 0, 0, 31, line);
        }
    }
    sr_close();
    return 0;
}
