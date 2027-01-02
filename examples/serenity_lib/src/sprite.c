/* スプライト、文字、3D の中のスプライト */
#include <stdlib.h>
#include <x68k/iocs.h>
#include "../serenity.h"
#include "regs.h"

#define BOARDS 512
#define SPHERES 8
#define BOARD_LAYER 100

static unsigned short widths[256], tops[256]; /* 絵の大きさ。0 は未登録 */
static unsigned long per_size[256];           /* 世界の大きさを倍率に直す値、Q8 */
static int drawn, dropped, layer;
static unsigned short font_color;

static unsigned long centers[256];            /* 絵の中心。上位が X、下位が Y */

static struct board {
    unsigned char id, alpha, add;
    long size;
} boards[BOARDS];
static struct point points[BOARDS + SPHERES];
static struct sr_dot dots[BOARDS + SPHERES];
static struct point spheres[SPHERES];
static short sphere_radius[SPHERES];
static int board_count, sphere_count;
static long fade_near, fade_far, fade; /* かすみを奥行きの値で表したもの */

void sr_sprite_reset(void)
{
    int i;

    S_CONTROL = S_CLEAR;
    S_FLAGS = 0x04;
    for (i = 0; i < 256; i++) widths[i] = 0;
    drawn = dropped = board_count = sphere_count = 0;
    layer = 200;
    font_color = 0;
}

static void measure(int id)
{
    per_size[id] = (unsigned long)sr_cam.focal * 256 / ((long)widths[id] * sr_cam.near);
}

void sr_sprite_camera(void)
{
    int i;

    if (!sr_cam.near) return;
    for (i = 0; i < 256; i++)
        if (widths[i]) measure(i);
    fade = 0;
    if (sr_cam.far > sr_cam.fog_near) {
        fade_near = sr_cam.near * 65536L / (sr_cam.fog_near > sr_cam.near ? sr_cam.fog_near : sr_cam.near);
        fade_far = sr_cam.near * 65536L / sr_cam.far;
        if (fade_near > fade_far) fade = 65536L / (fade_near - fade_far);
    }
}

/* ---- 絵 --------------------------------------------------------------- */
static int load(int id, int w, int h, const unsigned short *pixels)
{
    S_SPRITE_ID = id;
    S_DATA_SIZE = (unsigned long)w << 16 | h;
    S_TRANSPARENT = 0;
    S_DATA_ADDR = (unsigned long)pixels << 8;
    S_CONTROL = S_CREATE | S_UPDATE;
    if (!(S_STATUS & 1)) return SR_BAD;
    widths[id] = w;
    tops[id] = h;
    centers[id] = (unsigned long)(w / 2) << 16 | (h / 2);
    measure(id);
    return SR_OK;
}

int sr_image(int id, int w, int h, const unsigned short *pixels)
{
    if (id < 1 || id > 255 || (id >= 32 && id < 96) || w < 1 || w > 512 || h < 1 || h > 512
        || !pixels || (unsigned long)pixels & 1)
        return SR_BAD;
    return load(id, w, h, pixels);
}

int sr_image_glow(int id, int side, unsigned short color)
{
    unsigned short *pixels;
    int x, y, result;

    if (side < 2 || side > 64) return SR_BAD;
    pixels = malloc((long)side * side * 2);
    if (!pixels) return SR_FULL;
    for (y = 0; y < side; y++)
        for (x = 0; x < side; x++) {
            long dx = x * 2 - side + 1, dy = y * 2 - side + 1;
            long l = 1024 - (dx * dx + dy * dy) * 1024 / ((long)side * side); /* 端が 0 */
            int r, g, b, core;

            l = l <= 0 ? 0 : (l * l >> 10) * l >> 10;
            core = l > 700 ? (l - 700) / 12 : 0; /* 芯は白く */
            r = ((color >> 11) * l >> 10) + core;
            g = ((color >> 6 & 31) * l >> 10) + core;
            b = ((color & 31) * l >> 10) + core;
            pixels[y * side + x] = SR_RGB(r > 31 ? 31 : r, g > 31 ? 31 : g, b > 31 ? 31 : b);
        }
    result = sr_image(id, side, side, pixels);
    free(pixels); /* Sylvia が写し取った */
    return result;
}

/* ---- 描く ------------------------------------------------------------- */
void sr_layer(int n) { layer = n; }

/* 毎回すべてのレジスタに書く。前の値と比べて省くより速い */
static inline int put(int id, int left, int top, unsigned long center, unsigned long scale, int angle,
                      int alpha, int blend, int z)
{
    if (drawn >= S_QUEUE) {
        dropped++;
        return SR_FULL;
    }
    drawn++;
    S_SPRITE_ID = id;
    S_POSITION = (unsigned long)left << 16 | (unsigned short)top;
    S_CENTER = center;
    S_SCALE = scale;
    S_ANGLE = angle;
    S_ALPHA = alpha;
    S_BLEND_MODE = blend;
    S_Z_ORDER = z;
    S_CONTROL = S_DRAW;
    return SR_OK;
}

static inline int centered(int id, int x, int y, long sx, long sy, int angle, int alpha, int add, int z)
{
    unsigned long center;

    if ((unsigned)id > 255 || !widths[id]) return SR_BAD;
    if (alpha <= 0 || sx <= 0 || sy <= 0) return SR_OK;
    if (alpha > 255) alpha = 255;
    if (sx > 65535) sx = 65535;
    if (sy > 65535) sy = 65535;
    if ((unsigned)x >= (unsigned)sr_size || (unsigned)y >= (unsigned)sr_size) { /* 中心が画面の外 */
        long reach = (UMUL16(widths[id], sx) + UMUL16(tops[id], sy)) >> 9; /* 回しても、これより外には出ない */
        if (x < -reach || y < -reach || x > sr_size + reach || y > sr_size + reach) return SR_OK;
    }
    center = centers[id];
    return put(id, x - (int)(center >> 16), y - (int)(center & 0xFFFF), center,
               (unsigned long)sx << 16 | sy, angle, alpha, add != 0, z);
}

int sr_sprite(int id, int x, int y) { return centered(id, x, y, 256, 256, 0, 255, 0, layer); }

int sr_sprite_ex(int id, int x, int y, int scale_x, int scale_y, int angle, int alpha, int add)
{
    return centered(id, x, y, scale_x, scale_y, angle, alpha, add, layer);
}

int sr_sprites(const struct sr_item *t, int count, int add)
{
    volatile unsigned char *s = (volatile unsigned char *)SYLVIA;
    unsigned short size = sr_size;
    int first = drawn;

    /* 番地をレジスタに置いたままにさせる。毎回 32 bit の番地を読むより速い */
    __asm__("" : "+a"(s));
#define AT8(at) (*(volatile unsigned char *)(s + (at)))
#define AT16(at) (*(volatile unsigned short *)(s + (at)))
#define AT32(at) (*(volatile unsigned long *)(s + (at)))
    AT8(0x2A) = add != 0;
    AT16(0x24) = layer;
    for (; count > 0; count--, t++) {
        unsigned short scale = t->scale ? t->scale : 256;
        unsigned long center;

        if (!widths[t->image]) continue;
        if ((unsigned short)t->x >= size || (unsigned short)t->y >= size) { /* 端にかかるもの */
            centered(t->image, t->x, t->y, scale, scale, t->angle, t->alpha ? t->alpha : 255, add, layer);
            continue;
        }
        if (drawn >= S_QUEUE) {
            dropped += count;
            break;
        }
        drawn++;
        center = centers[t->image];
        AT8(0x02) = t->image;
        AT32(0x0E) = center;
        /* 上位と下位をまとめて引く。下位の借りが上位に及ばないよう、先に底上げする */
        AT32(0x04) = ((*(const unsigned long *)t | 0x8000UL) - center) ^ 0x8000UL;
        AT32(0x08) = (unsigned long)scale << 16 | scale;
        AT16(0x0C) = t->angle;
        AT8(0x14) = t->alpha ? t->alpha : 255;
        AT8(0x00) = S_DRAW;
    }
    return drawn - first;
}

/* 機械のフォントから、暗い縁の付いた文字を作る。明るい背景でも読める */
static void make_font(unsigned short color)
{
    static unsigned short glyph[10 * 18];
    int c, x, y, i, j;

    for (c = 0x21; c < 0x60; c++) {
        struct iocs_fntbuf font;
        _iocs_fntget(8, c, &font);
        for (i = 0; i < 180; i++) glyph[i] = 0;
        for (y = 0; y < 16; y++)
            for (x = 0; x < 8; x++)
                if (font.buffer[y] & 0x80 >> x)
                    for (j = 0; j < 3; j++)
                        for (i = 0; i < 3; i++) {
                            unsigned short *d = &glyph[(y + j) * 10 + x + i];
                            if (i == 1 && j == 1) *d = color;
                            else if (!*d) *d = SR_RGB(0, 1, 1);
                        }
        load(c, 10, 18, glyph);
    }
}

int sr_text(int x, int y, unsigned short color, const char *s)
{
    int result = SR_OK;

    if (!color) color = SR_RGB(31, 31, 31);
    if (font_color != color) make_font(font_color = color); /* 色を変えると作り直す */
    for (; *s; s++, x += 9) {
        int c = *s >= 'a' && *s <= 'z' ? *s - 32 : *s;
        if (c > 0x20 && c < 0x60 && x > -10 && x < sr_size)
            if (put(c, x, y, 0, 0x01000100, 0, 255, 0, layer) != SR_OK) result = SR_FULL;
    }
    return result;
}

/* ---- 3D の中のスプライト ------------------------------------------------ */
int sr_billboard(int id, long x, long y, long z, long size, int alpha, int add)
{
    struct board *b = &boards[board_count];
    struct point *p = &points[board_count];

    if (!sr_solid || id < 1 || id > 255 || !widths[id] || size < 0) return SR_BAD;
    if (board_count >= BOARDS) return SR_FULL;
    if (alpha <= 0) return SR_OK;
    b->id = id;
    b->alpha = alpha > 255 ? 255 : alpha;
    b->add = add != 0;
    b->size = size;
    p->x = x;
    p->y = y;
    p->z = z;
    board_count++;
    return SR_OK;
}

int sr_hide_behind(long x, long y, long z, int radius)
{
    if (!sr_solid) return SR_BAD;
    if (sphere_count >= SPHERES) return SR_FULL;
    spheres[sphere_count].x = x;
    spheres[sphere_count].y = y;
    spheres[sphere_count].z = z;
    sphere_radius[sphere_count++] = radius;
    return SR_OK;
}

static int hidden(const struct sr_dot *d)
{
    int i;

    for (i = 0; i < sphere_count; i++) {
        const struct sr_dot *s = &dots[board_count + i];
        /* 円の半径は、下でドットに直してある */
        if (d->depth < s->depth) {
            long dx = d->x - s->x, dy = d->y - s->y, r = sphere_radius[i];
            if (dx < r && dx > -r && dy < r && dy > -r && MUL16(dx, dx) + MUL16(dy, dy) < MUL16(r, r)) return 1;
        }
    }
    return 0;
}

void sr_sprite_flush(void)
{
    long last_size = -1;
    unsigned long last_per = 0, last_m = 0;
    int i;

    if (board_count) {
        for (i = 0; i < sphere_count; i++) points[board_count + i] = spheres[i];
        for (i = 0; i < board_count + sphere_count; i++) {
            points[i].x -= sr_cam.eye[0];
            points[i].y -= sr_cam.eye[1];
            points[i].z -= sr_cam.eye[2];
        }
        O_ARG_ADDR = (unsigned long)points;
        O_ARG_ADDR2 = (unsigned long)dots;
        O_ARG_COUNT = board_count + sphere_count;
        O_CMD = O_XFORM_POINTS; /* 位置の変換はまとめて Olivia に任せる */
        for (i = 0; i < sphere_count; i++) {
            unsigned long k = (unsigned long)dots[board_count + i].depth * sr_cam.focal / sr_cam.near;
            long r = (k >> 8) * sphere_radius[i] >> 8;
            sphere_radius[i] = r > 2000 ? 2000 : r;
        }
        for (i = 0; i < board_count; i++) {
            const struct board *b = &boards[i];
            const struct sr_dot *d = &dots[i];
            unsigned long m, scale;
            int alpha = b->alpha;

            if (!d->depth) continue; /* 視点の後ろ */
            if (fade && d->depth < fade_near) {
                long t = d->depth - fade_far;
                if (t <= 0) continue;
                alpha = MUL16(alpha, fade > 32767 || t > 32767 ? t * fade >> 8 : MUL16(t, fade) >> 8) >> 8;
            }
            if (sphere_count && hidden(d)) continue;
            /* 倍率 = 大きさ x 焦点距離 / (奥行き x 絵の幅) */
            m = (unsigned long)b->size >> 12;
            if (last_size != b->size || last_per != per_size[b->id]) { /* 同じ大きさが続くことが多い */
                last_size = b->size;
                last_per = per_size[b->id];
                last_m = m * last_per >> 8;
            }
            m = last_m;
            scale = m > 65535 ? (m >> 6) * (d->depth >> 6) : UMUL16(m, d->depth) >> 12;
            if (scale > 65535) scale = 65535;
            if (!scale) scale = 1;
            centered(b->id, d->x, d->y, scale, scale, 0, alpha, b->add, BOARD_LAYER);
        }
    }
    sr_stats.sprites = drawn;
    sr_stats.dropped = dropped;
    drawn = dropped = board_count = sphere_count = 0;
}
