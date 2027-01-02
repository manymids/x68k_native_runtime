/*
 * Sylvia スプライトエンジンのデモと計測(serenity ライブラリを使用)
 * X68030 Serenity 拡張が必要(xnr: --ext sylvia)
 *
 *   SYLVIA.X          デモ。上下: 1枚ずつ、左右: 16枚ずつ、SPACE: 動き、ESC: 終了
 *   SYLVIA.X BENCH    計測して表を出す。BENCH 0 から BENCH 2 で動きを1つだけ計測
 *
 * Sylvia の描画は CPU を使わない。計測しているのは、CPU が全部の
 * スプライトを動かし、ライブラリを通して描画を頼むまでの時間。
 */
#include <stdio.h>
#include <x68k/iocs.h>
#include "serenity.h"

/* ---- 設定 ------------------------------------------------------------ */
#define MAX_SPRITES 256 /* Sylvia の待ち行列の長さ */
#define SIDE 16
#define COLORS 8
#define AREA_W (256 - SIDE)
#define AREA_TOP 32 /* Sylvia は文字より手前に出るので、上の2行を空ける */
#define AREA_BOTTOM (256 - SIDE)

enum { MOVE, ROTATE, HIT, MODES };
static const char *const mode_name[MODES] = { "MOVE", "MOVE+ROTATE", "MOVE+ROTATE+HIT" };

struct sprite {
    short dx, dy, turn, grow;
};

static struct sprite sprites[MAX_SPRITES];
static struct sr_item items[MAX_SPRITES]; /* 位置、角度、大きさ。このまま描画に渡す */
static volatile short hits;

/* 左上が明るい玉に、回転が分かるように白い線を1本入れる */
static void make_pictures(void)
{
    static unsigned short picture[SIDE * SIDE];
    static const unsigned char tint[COLORS][3] = {
        { 4, 1, 1 }, { 1, 4, 1 }, { 1, 2, 4 }, { 4, 4, 1 },
        { 4, 1, 4 }, { 1, 4, 4 }, { 4, 2, 1 }, { 3, 3, 3 } };
    int c, x, y;

    for (c = 0; c < COLORS; c++) {
        for (y = 0; y < SIDE; y++)
            for (x = 0; x < SIDE; x++) {
                int dx = x * 2 - 15, dy = y * 2 - 15;
                int lx = x - 5, ly = y - 5;
                int light = 31 - (lx * lx + ly * ly) / 6;
                unsigned short dot = 0; /* 透明 */

                if (light < 8) light = 8;
                if (dx * dx + dy * dy < 240)
                    dot = SR_RGB(light * tint[c][0] / 4, light * tint[c][1] / 4, light * tint[c][2] / 4);
                if (dot && x >= 8 && (y == 7 || y == 8))
                    dot = SR_RGB(31, 31, 31);
                picture[y * SIDE + x] = dot;
            }
        sr_image(1 + c, SIDE, SIDE, picture);
    }
}

static void sprites_init(void)
{
    int i;

    for (i = 0; i < MAX_SPRITES; i++) {
        struct sprite *s = &sprites[i];
        struct sr_item *t = &items[i];
        t->image = 1 + (i & (COLORS - 1));
        t->x = SIDE / 2 + sr_random(AREA_W);
        t->y = SIDE / 2 + AREA_TOP + sr_random(AREA_BOTTOM - AREA_TOP);
        s->dx = (1 + sr_random(2)) * (sr_random(2) ? 1 : -1);
        s->dy = (1 + sr_random(2)) * (sr_random(2) ? 1 : -1);
        t->angle = sr_random(32767) * 2;
        s->turn = 0x200 + sr_random(0x400);
        t->scale = 0x80 + sr_random(0x100);
        s->grow = sr_random(2) ? 4 : -4;
    }
}

/* MOVE では回さず、等倍で描く */
static void straighten(void)
{
    int i;
    for (i = 0; i < MAX_SPRITES; i++) items[i].angle = 0, items[i].scale = 0x100;
}

/* count 枚を1コマ動かし、描画を頼む。計測の対象はこの関数だけ */
static void update(int count, int mode)
{
    struct sprite *s = sprites;
    struct sr_item *t = items;
    int i, hit = 0;
    const short px = 128, py = 208; /* 当たり判定の相手(自機のつもり) */

    sr_begin();
    for (i = 0; i < count; i++, s++, t++) {
        t->x += s->dx;
        t->y += s->dy;
        if ((unsigned short)(t->x - SIDE / 2) > AREA_W) s->dx = -s->dx, t->x += s->dx * 2;
        if (t->y < AREA_TOP + SIDE / 2 || t->y > AREA_BOTTOM + SIDE / 2) s->dy = -s->dy, t->y += s->dy * 2;
        if (mode != MOVE) {
            t->angle += s->turn;
            t->scale += s->grow;
            if (t->scale < 0x80 || t->scale > 0x180) s->grow = -s->grow;
            if (mode == HIT) {
                short dx = t->x - px, dy = t->y - py;
                if (dx > -12 && dx < 12 && dy > -12 && dy < 12) hit++;
            }
        }
    }
    sr_sprites(items, count, 0);
    sr_end(); /* ここまでの分をまとめて画面へ */
    hits = hit;
}

static void wait_vblank(void)
{
    unsigned long now = sr_vblanks;
    while (sr_vblanks == now)
        ;
}

/* ---- 計測 ------------------------------------------------------------ */
/* update 1回の時間(マイクロ秒)。1秒以上くり返した平均 */
static unsigned long time_update(int count, int mode)
{
    unsigned long start, now, times = 0;

    sprites_init();
    if (mode == MOVE) straighten();
    sr_wait(0); /* 帰線を待つ時間は含めない */
    start = _iocs_ontime().sec;
    while ((now = _iocs_ontime().sec) == start)
        ;
    start = now;
    do {
        update(count, mode);
        times++;
        now = _iocs_ontime().sec;
    } while (now - start < 100);
    return (now - start) * 10000 / times;
}

/* frames フレームに1回の更新を、60回続けて一度も遅れずにできるか */
static int fits(int count, int mode, int frames)
{
    unsigned long next;
    int i;

    sprites_init();
    if (mode == MOVE) straighten();
    sr_wait(0);
    wait_vblank();
    next = sr_vblanks;
    for (i = 0; i < 60; i++) {
        update(count, mode);
        next += frames;
        if ((long)(sr_vblanks - next) >= 0) return 0; /* 間に合わなかった */
        while ((long)(sr_vblanks - next) < 0)
            ;
    }
    return 1;
}

static int most(int mode, int frames)
{
    int low = 0, high = MAX_SPRITES;

    while (low < high) {
        int middle = (low + high + 1) / 2;
        if (fits(middle, mode, frames)) low = middle;
        else high = middle - 1;
    }
    return low;
}

static unsigned long results[MODES][4];
static const int counts[4] = { 32, 64, 128, 256 };

static void bench(int first, int last)
{
    int mode, i;
    int full[MODES], half[MODES];
    unsigned long start, period;

    wait_vblank();
    start = _iocs_ontime().sec;
    for (i = 0; i < 300; i++) wait_vblank();
    period = (_iocs_ontime().sec - start) * 10000 / 300;

    for (mode = first; mode <= last; mode++) {
        for (i = 0; i < 4; i++) results[mode][i] = time_update(counts[i], mode);
        full[mode] = most(mode, 1);
        half[mode] = most(mode, 2);
    }
    sr_close();
    printf("FRAME %lu us\n", period);
    for (mode = first; mode <= last; mode++) {
        printf("%-16s", mode_name[mode]);
        for (i = 0; i < 4; i++) printf(" %d=%luus", counts[i], results[mode][i]);
        printf(" MAX/1F=%d MAX/2F=%d\n", full[mode], half[mode]);
    }
    printf("BENCH END\n");
}

/* ---- デモ ------------------------------------------------------------ */
static void demo(void)
{
    int count = 64, mode = ROTATE, updates = 0, before = 0, held = 0;

    sprites_init();
    _iocs_b_putmes(3, 0, 1, 31, "UP/DOWN/LEFT/RIGHT SPACE ESC");
    for (;;) {
        int keys = _iocs_bitsns(7), space = _iocs_bitsns(6) & 0x20, pressed;

        if (_iocs_bitsns(0) & 0x02) break;
        pressed = keys & ~before;
        held = keys & 0x78 ? held + 1 : 0;
        if (held > 20 && held % 4 == 0) pressed = keys; /* 押し続けると連続 */
        if (pressed & 0x10) count++;
        if (pressed & 0x40) count--;
        if (pressed & 0x20) count += 16;
        if (pressed & 0x08) count -= 16;
        if (count < 1) count = 1;
        if (count > MAX_SPRITES) count = MAX_SPRITES;
        if (space && !(before & 0x100)) {
            mode = (mode + 1) % MODES;
            if (mode == MOVE) straighten();
        }
        before = keys | (space ? 0x100 : 0);

        update(count, mode);
        if (++updates % 55 == 0) { /* 約1秒ごと */
            char line[40];
            sprintf(line, "%3d %-15s %2d.%dFPS", count, mode_name[mode], sr_stats.fps10 / 10,
                    sr_stats.fps10 % 10);
            _iocs_b_putmes(3, 0, 0, 31, line);
        }
    }
    sr_close();
}

int main(int argc, char **argv)
{
    int result = sr_open_sprites(256);

    if (result != SR_OK) {
        printf(result == SR_NO_ENGINE ? "Sylvia is not fitted (xnr: --ext sylvia)\n" : "cannot start\n");
        return 1;
    }
    make_pictures();
    if (argc > 1 && (argv[1][0] | 0x20) == 'b') {
        int only = argc > 2 ? argv[2][0] - '0' : -1;
        if (only >= 0 && only < MODES) bench(only, only);
        else bench(0, MODES - 1);
    } else
        demo();
    return 0;
}
