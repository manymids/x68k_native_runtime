/* 立体の並べ替え、視野の外の省略、空 */
#include "../serenity.h"
#include "regs.h"

#define MOST 256
#define BANDS 32
#define BACKS 16
#define SHAPES 64

static struct entry {
    struct sr_object object;
    long depth;
    unsigned char model, soft;
} entries[MOST];
static short order[MOST];
static struct item items[MOST];
static struct prim sky[BANDS], backs[BACKS], shapes[SHAPES];
static int count, sky_count, back_count, shape_count, culled;

void sr_scene_reset(void)
{
    count = sky_count = back_count = shape_count = culled = 0;
}

int sr_draw(int model, long x, long y, long z, int yaw)
{
    struct sr_object o = { .x = x, .y = y, .z = z, .yaw = yaw };
    return sr_draw_object(model, &o);
}

long sr_visible(int model, const struct sr_object *o)
{
    long x, y, z, depth, side, down, reach, radius;

    if (model < 0 || model > 127 || !sr_radius[model]) return SR_HIDDEN;
    /* 視点から見た位置(整数) */
    x = (o->x - sr_cam.eye[0]) >> 16;
    y = (o->y - sr_cam.eye[1]) >> 16;
    z = (o->z - sr_cam.eye[2]) >> 16;
    depth = MUL(x, sr_cam.front[0]) + MUL(y, sr_cam.front[1]) + MUL(z, sr_cam.front[2]);
    if (o->flags & SR_ALWAYS) return depth;
    radius = o->scale ? (long)(UMUL16(sr_radius[model], o->scale) >> 8) + 1 : sr_radius[model];
    if (radius > 32767) radius = 32767;
    if (depth < sr_cam.near - radius || (sr_cam.far && depth > sr_cam.far + radius)) return SR_HIDDEN;
    reach = (MUL16(depth, sr_cam.edge) >> 8) + (MUL16(radius, sr_cam.spread) >> 8) + 2;
    side = MUL(x, sr_cam.right[0]) + MUL(y, sr_cam.right[1]) + MUL(z, sr_cam.right[2]);
    if (side > reach || -side > reach) return SR_HIDDEN;
    down = MUL(x, sr_cam.down[0]) + MUL(y, sr_cam.down[1]) + MUL(z, sr_cam.down[2]);
    return down > reach || -down > reach ? SR_HIDDEN : depth;
}

int sr_draw_object(int model, const struct sr_object *o)
{
    struct entry *e;
    long depth;

    if (model < 0 || model > 127 || !sr_radius[model]) return SR_BAD;
    depth = sr_visible(model, o);
    if (depth == SR_HIDDEN) {
        culled++;
        return SR_OK;
    }
    if (count >= MOST) return SR_FULL;
    e = &entries[count];
    e->object = *o;
    e->model = model;
    e->depth = depth;
    e->soft = (o->alpha && o->alpha < 255) || (o->flags & SR_ADD);
    order[count] = count;
    count++;
    return SR_OK;
}

int sr_shape(const short x[4], const short y[4], unsigned short color, int alpha, unsigned short depth)
{
    struct prim *p;
    int i;

    if (!sr_solid) return SR_BAD;
    if (alpha <= 0) return SR_OK;
    if (depth ? shape_count >= SHAPES : back_count >= BACKS) return SR_FULL;
    p = depth ? &shapes[shape_count++] : &backs[back_count++];
    p->type = 0;
    p->corners = 4;
    p->color = color;
    p->flags = depth ? 0x20 : 0; /* 0x20: 奥行きは見るが書かない */
    p->alpha = alpha > 255 ? 255 : alpha;
    p->z = depth;
    for (i = 0; i < 4; i++) p->x[i] = x[i], p->y[i] = y[i];
    return SR_OK;
}

/* 不透明は近い順(隠れる面を早く捨てられ、あふれても遠くから消える)。
   半透明はその後に、遠い順。1つの数にして比べる */
static void sort(void)
{
    static long keys[MOST];
    int gap, i, j;

    for (i = 0; i < count; i++) {
        long depth = entries[i].depth;
        keys[i] = entries[i].soft ? 0x40000000 - depth : depth;
    }
    for (gap = count > 40 ? 13 : count > 12 ? 4 : 1; gap > 0; gap /= 3)
        for (i = gap; i < count; i++) {
            long key = keys[i];
            short now = order[i];
            if (keys[i - gap] <= key) continue; /* もう並んでいる */
            for (j = i; j >= gap && keys[j - gap] > key; j -= gap)
                keys[j] = keys[j - gap], order[j] = order[j - gap];
            keys[j] = key, order[j] = now;
        }
}

static void send(int n)
{
    if (!n) return;
    O_ARG_ADDR = (unsigned long)items;
    O_ARG_COUNT = n;
    O_CMD = O_DRAW_LIST;
}

/* DRAW_LIST の回す順は Z・Y・X で、yaw・pitch・roll の順と違う。傾いた物は行列で描く */
static void draw_tilted(const struct entry *e)
{
    static long matrix[12];
    const struct sr_object *o = &e->object;
    int scale = o->scale ? o->scale : 256, r;
    long m[3][3];

    sr_rotation(m, o->yaw, o->pitch, o->roll);
    for (r = 0; r < 3; r++) {
        long *to = &matrix[r * 4];
        if (o->spin) {
            long s = sr_sin(o->spin), c = sr_cos(o->spin), side = m[r][0], front = m[r][2];
            m[r][0] = MUL(side, c) - MUL(front, s);
            m[r][2] = MUL(side, s) + MUL(front, c);
        }
        to[0] = scale == 256 ? m[r][0] * 4 : m[r][0] * scale >> 6;
        to[1] = scale == 256 ? m[r][1] * 4 : m[r][1] * scale >> 6;
        to[2] = scale == 256 ? m[r][2] * 4 : m[r][2] * scale >> 6;
    }
    matrix[3] = o->x - sr_cam.eye[0];
    matrix[7] = o->y - sr_cam.eye[1];
    matrix[11] = o->z - sr_cam.eye[2];
    O_MAT_DST = 2;
    O_ARG_ADDR = (unsigned long)matrix;
    O_CMD = O_LOAD_MATRIX;
    O_MODEL_ID = e->model;
    O_COLOR_MOD = o->color ? o->color : 0xFFFF;
    O_ALPHA = o->alpha ? o->alpha : 255;
    O_BLEND_MODE = (o->flags & SR_ADD) != 0;
    O_FLAGS = o->flags & SR_WIRE ? 0x000A : 0x0002;
    O_CMD = O_DRAW_MODEL;
    O_ALPHA = 255;
    O_BLEND_MODE = 0;
    O_FLAGS = 0x0002;
}

static void send_shapes(const struct prim *from, int n)
{
    if (!n) return;
    O_ARG_ADDR = (unsigned long)from;
    O_ARG_COUNT = n;
    O_CMD = O_DRAW_PRIMS;
}

void sr_scene_flush(void)
{
    int i, n = 0;

    send_shapes(sky, sky_count);
    send_shapes(backs, back_count);
    sort();
    for (i = 0; i < count; i++) {
        const struct entry *e = &entries[order[i]];
        const struct sr_object *o = &e->object;
        struct item *at = &items[n];

        if ((o->pitch | o->roll) & 0xFFFF) { /* それまでの分を送って、順番を守る */
            send(n);
            n = 0;
            draw_tilted(e);
            continue;
        }
        at->model = e->model;
        at->flags = 1 | (o->flags & SR_ADD ? 4 : 0) | (o->flags & SR_WIRE ? 8 : 0);
        at->ax = at->az = 0;
        at->ay = o->yaw + o->spin;
        at->scale = o->scale ? o->scale : 256;
        at->x = o->x - sr_cam.eye[0];
        at->y = o->y - sr_cam.eye[1];
        at->z = o->z - sr_cam.eye[2];
        at->color = o->color ? o->color : 0xFFFF;
        at->alpha = o->alpha ? o->alpha : 255;
        n++;
    }
    send(n);
    send_shapes(shapes, shape_count);
    sr_stats.models = count;
    sr_stats.culled = culled;
}

/* ---- 空 -------------------------------------------------------------- */
static unsigned short between(unsigned short a, unsigned short b, int t, int all)
{
    int r = a >> 11, g = a >> 5 & 63, c = a & 31;
    r += ((b >> 11) - r) * t / all;
    g += ((b >> 5 & 63) - g) * t / all;
    c += ((b & 31) - c) * t / all;
    return r << 11 | g << 5 | c;
}

void sr_sky_bands(const unsigned short *colors, int bands, int tall)
{
    /* (ux,uy) は画面での「上」、sink はその向きに測った地平線の位置 */
    long ux = -sr_cam.right[1], uy = -sr_cam.down[1], sink, hx, hy;
    int len = sr_root(ux * ux + uy * uy), i, wide = sr_size * 2, dx, dy, lx, ly;

    if (bands > BANDS) bands = BANDS;
    if (!sr_solid || bands < 1) return;
    if (len < 1500) len = 1500; /* 真上や真下 */
    ux = ux * 16384 / len;
    uy = uy * 16384 / len;
    sink = sr_cam.front[1] * sr_cam.focal / len;
    hx = sr_size / 2 + MUL(ux, sink);
    hy = sr_size / 2 + MUL(uy, sink);
    dx = MUL(uy, wide);
    dy = MUL(ux, wide);
    lx = hx, ly = hy;
    for (i = 0; i < bands; i++) {
        struct prim *p = &sky[i];
        int b = i == bands - 1 ? sr_size * 4 : (i + 1) * tall, nx = hx + MUL(ux, b), ny = hy + MUL(uy, b);

        p->type = 0;
        p->corners = 4;
        p->color = colors[i];
        p->flags = 0;
        p->alpha = 255;
        p->z = 0;
        p->x[0] = lx - dx, p->y[0] = ly + dy;
        p->x[1] = lx + dx, p->y[1] = ly - dy;
        p->x[2] = nx + dx, p->y[2] = ny - dy;
        p->x[3] = nx - dx, p->y[3] = ny + dy;
        lx = nx, ly = ny;
    }
    sky_count = bands;
}

void sr_sky(unsigned short horizon, unsigned short middle, unsigned short top)
{
    enum { COLORS = 24, HALF = COLORS / 2 };
    static unsigned short colors[COLORS], last[3];
    static char ready;
    int i;

    if (!ready || last[0] != horizon || last[1] != middle || last[2] != top) {
        for (i = 0; i < COLORS; i++) /* 色は変わったときだけ作る */
            colors[i] = i < HALF ? between(horizon, middle, i, HALF) : between(middle, top, i - HALF, HALF - 1);
        last[0] = horizon, last[1] = middle, last[2] = top;
        ready = 1;
    }
    sr_sky_bands(colors, COLORS, sr_size / COLORS + 1);
}
