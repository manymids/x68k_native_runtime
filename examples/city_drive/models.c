/* 街、道路、車を起動時に作って登録する */
#include "city.h"

struct spot lamps[LAMPS], spots[BLOCKS][SPOTS];
unsigned char spot_count[BLOCKS];

static int failures;

#define DEEP 20000

int hash(int a, int b, int c)
{
    unsigned long n = (unsigned long)a * 374761393UL + (unsigned long)b * 668265263UL
                    + (unsigned long)c * 974634777UL;
    n = (n ^ n >> 13) * 1274126177UL;
    return (n ^ n >> 16) & 255;
}

static void finish(int id, int both)
{
    if (sr_model_end(id, both) != SR_OK) failures++;
}

/* 上を向いた四角 */
static void flat(int x0, int z0, int x1, int z1, int y, int color, int glow)
{
    int v = sr_vertex(x0, y, z0);
    sr_vertex(x1, y, z0), sr_vertex(x1, y, z1), sr_vertex(x0, y, z1);
    (glow ? sr_face_glow : sr_face)(v, v + 1, v + 2, v + 3, color, 0, DEEP, 0);
}

/* 立った四角。side は 0:+X 1:-X 2:+Z 3:-Z を向く。at はその軸の位置、a0-a1 は横の範囲 */
static void upright(int side, int at, int a0, int a1, int y0, int y1, int color, int glow)
{
    int inside = at + (side & 1 ? 1000 : -1000), v;

    if (side < 2) {
        v = sr_vertex(at, y0, a0);
        sr_vertex(at, y0, a1), sr_vertex(at, y1, a1), sr_vertex(at, y1, a0);
        (glow ? sr_face_glow : sr_face)(v, v + 1, v + 2, v + 3, color, inside, (y0 + y1) / 2, (a0 + a1) / 2);
    } else {
        v = sr_vertex(a0, y0, at);
        sr_vertex(a1, y0, at), sr_vertex(a1, y1, at), sr_vertex(a0, y1, at);
        (glow ? sr_face_glow : sr_face)(v, v + 1, v + 2, v + 3, color, (a0 + a1) / 2, (y0 + y1) / 2, inside);
    }
}

/* 区画の4辺に同じものを置くための座標。side の辺で、中心から out、辺に沿って along */
static void on_side(int side, int out, int along, int *x, int *z)
{
    int s = side & 1 ? -out : out;
    *x = side < 2 ? s : along;
    *z = side < 2 ? along : s;
}

static void strip(int side, int out0, int out1, int a0, int a1, int y, int color, int glow)
{
    int x0, z0, x1, z1;
    on_side(side, out0, a0, &x0, &z0);
    on_side(side, out1, a1, &x1, &z1);
    flat(x0, z0, x1, z1, y, color, glow);
}

/* ---- 建物 ------------------------------------------------------------ */
static const unsigned short walls[6] = {
    SR_RGB(13, 12, 13), SR_RGB(9, 10, 14), SR_RGB(15, 11, 9), SR_RGB(11, 12, 12), SR_RGB(8, 8, 11), SR_RGB(14, 13, 11) };
static const unsigned short rooms[8] = { /* 窓の明かり */
    SR_RGB(31, 26, 14), SR_RGB(30, 28, 20), SR_RGB(24, 28, 31), SR_RGB(28, 21, 10),
    SR_RGB(31, 24, 12), SR_RGB(22, 26, 28), SR_RGB(29, 27, 18), SR_RGB(20, 16, 9) };
static const unsigned short dark_rooms[4] = {
    SR_RGB(4, 4, 8), SR_RGB(5, 5, 9), SR_RGB(3, 4, 7), SR_RGB(7, 6, 9) };
static const unsigned short shops[6] = {
    SR_RGB(31, 30, 26), SR_RGB(20, 31, 24), SR_RGB(31, 23, 10), SR_RGB(31, 14, 12), SR_RGB(18, 26, 31), SR_RGB(31, 28, 16) };
static const unsigned short neons[4] = {
    SR_RGB(31, 6, 16), SR_RGB(4, 26, 31), SR_RGB(8, 31, 10), SR_RGB(31, 22, 4) };
static const unsigned char neon_light[4] = { L_PINK, L_CYAN, L_GREEN, L_AMBER };

static int room(int a, int b, int c, int lit)
{
    int n = hash(a, b, c);
    return n < lit ? rooms[n & 7] : dark_rooms[n & 3];
}

static int half_light(int color) /* 遠くの窓の帯。半分は消えている分だけ暗く */
{
    return (color >> 1 & 0x7BEF) + 0x0841;
}

/* 道に面した壁の窓。壁より先に登録すると、遠くでもちらつかない */
static void facade(int side, int at, int a0, int a1, int high, int seed, int detail)
{
    int out = side & 1 ? at - 2 : at + 2, wide = a1 - a0, style = hash(seed, 1, 0) % 3, i, k;
    int lit = 90 + hash(seed, 2, 0) / 3;

    upright(side, out, a0 + 8, a1 - 8, -5, -32, shops[hash(seed, side, 3) % 6], 1); /* 1階の店 */
    if (!detail) { /* 遠くは帯だけ */
        int bands = high > 260 ? 4 : 2, tall = (high - 60) / bands;
        for (i = 0; i < bands; i++)
            upright(side, out, a0 + 10, a1 - 10, -52 - i * tall, -52 - i * tall - tall * 3 / 5,
                    half_light(rooms[hash(seed, i, 4) & 7]), 1);
        return;
    }
    if (style == 0) { /* 事務所: 横に長い窓 */
        int floors = (high - 50) / 40;
        if (floors > 8) floors = 8;
        for (i = 0; i < floors; i++) {
            int y = -52 - i * (high - 60) / floors, cut = a0 + wide / 4 + hash(seed, i, side) * wide / 512;
            upright(side, out, a0 + 8, cut - 3, y, y - 20, room(seed, i, side + 10, lit + 30), 1);
            upright(side, out, cut + 3, a1 - 8, y, y - 20, room(seed, i, side + 20, lit + 30), 1);
        }
    } else if (style == 1) { /* 縦の窓 */
        int columns = wide / 44, step = wide / columns;
        for (i = 0; i < columns; i++) {
            int x = a0 + i * step + step / 4, middle = -60 - hash(seed, i, side + 30) * (high - 110) / 256;
            upright(side, out, x, x + step / 2, -48, middle + 4, room(seed, i, side + 40, lit + 50), 1);
            upright(side, out, x, x + step / 2, middle - 4, 14 - high, room(seed, i, side + 50, lit), 1);
        }
    } else { /* 住宅: 小さな窓。明かりのある所だけ */
        int rows = (high - 50) / 42, step = wide / 5;
        if (rows > 7) rows = 7;
        for (i = 0; i < rows; i++)
            for (k = 0; k < 5; k++) {
                int x = a0 + k * step + step / 5, y = -56 - i * (high - 60) / rows;
                if (hash(seed + i, k, side + 60) < lit - 10)
                    upright(side, out, x, x + step * 3 / 5, y, y - 17, rooms[hash(seed, i * 5 + k, side) & 7], 1);
            }
    }
}

static void add_spot(int v, int x, int y, int z, int color, int size)
{
    struct spot *s = &spots[v][spot_count[v]];
    if (spot_count[v] >= SPOTS) return;
    spot_count[v]++;
    s->x = x, s->y = y, s->z = z, s->color = color, s->size = size;
}

static void make_block(int v, int detail)
{
    static const short edge[4] = { -WALL, -120, 130, WALL };
    int pass, i, j, s;

    sr_model_begin(1024, 420);
    for (pass = 0; pass < 2; pass++) /* 0: 窓と看板 1: 壁 */
        for (j = 0; j < 3; j++)
            for (i = 0; i < 3; i++) {
                int seed = v * 16 + j * 3 + i, x0 = edge[i], x1 = edge[i + 1], z0 = edge[j], z1 = edge[j + 1];
                int high = 110 + hash(seed, 7, 7) * 3 / 2, middle = i == 1 && j == 1;

                if (hash(seed, 8, 8) > 205) high += 230; /* ときどき高い塔 */
                if (middle) high += 160, x0 += 20, x1 -= 20, z0 += 20, z1 -= 20;
                if (pass == 0) {
                    if (middle) continue; /* 道からは見えない */
                    for (s = 0; s < 4; s++) {
                        int faces_road = s == 0 ? i == 2 : s == 1 ? i == 0 : s == 2 ? j == 2 : j == 0;
                        int at = s == 0 ? x1 : s == 1 ? x0 : s == 2 ? z1 : z0;
                        int a0 = s < 2 ? z0 : x0, a1 = s < 2 ? z1 : x1, n = hash(seed, s, 9);
                        if (!faces_road) continue;
                        if (n > 130) { /* 壁から突き出した看板 */
                            int k = n & 3, along = a0 + 20 + n * (a1 - a0 - 40) / 256, far = s & 1 ? at - 22 : at + 22;
                            int low = -46 - (n & 31), top = low - 50 - (n & 63), x, z;
                            if (top < -high) top = -high;
                            if (s < 2) {
                                upright(2, along + 4, at < far ? at : far, at < far ? far : at, low, top, neons[k], 1);
                                upright(3, along - 4, at < far ? at : far, at < far ? far : at, low, top, neons[k], 1);
                            } else {
                                upright(0, along + 4, at < far ? at : far, at < far ? far : at, low, top, neons[k], 1);
                                upright(1, along - 4, at < far ? at : far, at < far ? far : at, low, top, neons[k], 1);
                            }
                            x = s < 2 ? far : along, z = s < 2 ? along : far;
                            if (detail) add_spot(v, x, (low + top) / 2, z, neon_light[k], 70);
                        }
                        facade(s, at, a0, a1, high, seed, detail);
                    }
                    if (high > 420 && detail) add_spot(v, (x0 + x1) / 2, -high - 12, (z0 + z1) / 2, L_RED, 40);
                } else {
                    int wall = walls[hash(seed, 4, 4) % 6];
                    for (s = 0; s < 4; s++)
                        upright(s, s == 0 ? x1 : s == 1 ? x0 : s == 2 ? z1 : z0, s < 2 ? z0 : x0, s < 2 ? z1 : x1,
                                0, -high, wall, 0);
                    flat(x0, z0, x1, z1, -high, SR_RGB(7, 7, 9), 0);
                    if (detail && high > 200) /* 屋上の小屋 */
                        sr_box(x0 + 40, -high - 30, z0 + 40, x0 + 110, -high, z0 + 100, wall, SR_RGB(7, 7, 9));
                }
            }
    finish((detail ? M_BLOCK : M_BLOCK_FAR) + v, 0);
}

/* ---- 道路 ------------------------------------------------------------ */
#define ASPHALT SR_RGB(7, 7, 9)
#define PAINT SR_RGB(23, 23, 22)

static void make_ground(int detail)
{
    int s, i, k, n = 0;

    sr_model_begin(1024, 300);
    /* 白線は路面より先に */
    for (s = 0; s < 4; s++) {
        for (i = 0; i < 4; i++) /* 中央線 */
            strip(s, 509, 512, -372 + i * 186, -372 + i * 186 + 186, -1, SR_RGB(26, 18, 5), 0);
        if (!detail) continue;
        for (i = 0; i < 7; i++) strip(s, 463, 465, -350 + i * 104, -350 + i * 104 + 52, -1, PAINT, 0);
        for (k = -1; k <= 1; k += 2)
            for (i = 0; i < 4; i++) /* 横断歩道 */
                strip(s, 420 + i * 24, 432 + i * 24, k < 0 ? -410 : 380, k < 0 ? -380 : 410, -1, PAINT, 0);
        /* 停止線。左側通行なので、辺ごとに片方の端だけ */
        k = s == 0 || s == 3 ? 1 : -1;
        strip(s, KERB + 2, 508, k < 0 ? -374 : 368, k < 0 ? -368 : 374, -1, PAINT, 0);
    }
    for (s = 0; s < 4; s++) {
        for (i = 0; i < 4; i++) strip(s, KERB, 512, -416 + i * 208, -208 + i * 208, 0, ASPHALT, 0);
        flat(s & 1 ? -512 : KERB, s & 2 ? -512 : KERB, s & 1 ? -KERB : 512, s & 2 ? -KERB : 512, 0, ASPHALT, 0);
        for (i = 0; i < (detail ? 3 : 1); i++) { /* 歩道 */
            int wide = detail ? 277 : 832;
            strip(s, WALL - 6, KERB, -416 + i * wide, -416 + i * wide + wide, -3, SR_RGB(14, 13, 14), 0);
        }
        if (!detail) continue;
        for (i = 0; i < 2; i++)
            upright(s, s & 1 ? -KERB : KERB, -416 + i * 416, i * 416, 0, -3, SR_RGB(19, 18, 18), 0);
        for (i = -1; i <= 1; i++) { /* 街灯: 柱、腕、明かり */
            int at = i * 300, x, z, tx, tz;
            on_side(s, 408, at, &x, &z);
            on_side(s, 438, at, &tx, &tz);
            for (k = 0; k < 4; k++)
                upright(k, (k < 2 ? x : z) + (k & 1 ? -1 : 1), (k < 2 ? z : x) - 1, (k < 2 ? z : x) + 1, -3, -66,
                        SR_RGB(12, 12, 13), 0);
            for (k = 0; k < 2; k++)
                upright(s < 2 ? 2 + k : k, at, s < 2 ? (x < tx ? x : tx) : (z < tz ? z : tz),
                        s < 2 ? (x < tx ? tx : x) : (z < tz ? tz : z), -66, -68, SR_RGB(12, 12, 13), 0);
            {
                int v = sr_vertex(tx - 5, -65, tz - 5);
                sr_vertex(tx + 5, -65, tz - 5), sr_vertex(tx + 5, -65, tz + 5), sr_vertex(tx - 5, -65, tz + 5);
                sr_face_glow(v, v + 1, v + 2, v + 3, SR_RGB(31, 27, 16), 0, -DEEP, 0);
            }
            lamps[n].x = tx, lamps[n].y = -64, lamps[n].z = tz;
            lamps[n].color = L_SODIUM, lamps[n].size = 46;
            n++;
        }
    }
    finish(detail ? M_GROUND : M_GROUND_FAR, 0);
}

static void disc(int x, int z, int r, int y, int color)
{
    int v = 0, i;
    for (i = 0; i < 8; i++) {
        int p = sr_vertex(x + (sr_cos(i * 8192 + 4096) * r >> 14), y, z + (sr_sin(i * 8192 + 4096) * r >> 14));
        if (i == 0) v = p;
    }
    for (i = 1; i < 6; i += 2) sr_face_glow(v, v + i, v + i + 1, v + i + 2, color, x, DEEP, z);
}

static void make_road_lights(void)
{
    int i;

    /* 街灯が照らす路面。加算で重ねる */
    sr_model_begin(LAMPS * 16, LAMPS * 6);
    for (i = 0; i < LAMPS; i++) {
        disc(lamps[i].x, lamps[i].z, 84, -4, SR_RGB(2, 1, 0));
        disc(lamps[i].x, lamps[i].z, 46, -4, SR_RGB(3, 2, 1));
    }
    finish(M_POOLS, 1);

    /* 前照灯が照らす路面。前が +Z */
    sr_model_begin(32, 8);
    for (i = 0; i < 4; i++) {
        static const short from[5] = { 24, 52, 110, 200, 330 }, wide[5] = { 8, 15, 24, 33, 40 };
        static const unsigned short color[4] = {
            SR_RGB(2, 2, 1), SR_RGB(4, 4, 3), SR_RGB(3, 3, 2), SR_RGB(1, 1, 1) };
        int v = sr_vertex(-wide[i], -2, from[i]);
        sr_vertex(wide[i], -2, from[i]);
        sr_vertex(wide[i + 1], -2, from[i + 1]), sr_vertex(-wide[i + 1], -2, from[i + 1]);
        sr_face_glow(v, v + 1, v + 2, v + 3, color[i], 0, DEEP, 0);
    }
    finish(M_BEAM, 1);

    sr_model_begin(16, 8); /* 車の影 */
    flat(-10, -23, 10, 23, -2, 0, 1);
    flat(-7, -25, 7, 25, -2, 0, 1);
    finish(M_SHADOW, 1);

    /* 交差点の信号機。中心から見て、4方向の奥の左に1本ずつ */
    sr_model_begin(200, 120);
    for (i = 0; i < 4; i++) {
        /* 進む向き: 0:+Z 1:+X 2:-Z 3:-X */
        static const signed char fx[4] = { 0, 1, 0, -1 }, fz[4] = { 1, 0, -1, 0 };
        int px = fx[i] * 112 - fz[i] * 112, pz = fz[i] * 112 + fx[i] * 112; /* 柱 */
        int hx = fx[i] * 112 - fz[i] * 52, hz = fz[i] * 112 + fx[i] * 52;    /* 灯 */
        int wx = fz[i] ? 13 : 3, wz = fz[i] ? 3 : 13;
        sr_box(px - 2, -74, pz - 2, px + 2, 0, pz + 2, SR_RGB(13, 13, 14), SR_RGB(13, 13, 14));
        sr_box(px < hx ? px : hx, -72, pz < hz ? pz : hz, (px < hx ? hx : px) + 1, -70, (pz < hz ? hz : pz) + 1,
               SR_RGB(13, 13, 14), SR_RGB(13, 13, 14));
        sr_box(hx - wx, -76, hz - wz, hx + wx, -66, hz + wz, SR_RGB(5, 6, 6), SR_RGB(5, 6, 6));
    }
    finish(M_SIGNAL, 0);
}

/* ---- 車。モデルは実寸の8倍で、scale 32 で描く。前が +Z ------------------------ */
struct station { short z, low, belt, top, belt_y, top_y; }; /* 幅の半分と高さ */

#define GLASS SR_RGB(4, 6, 9)
#define BLACK SR_RGB(2, 2, 3)

/* glass0 から glass1 の手前の区間が客室。その両端の上面は窓ガラス */
static void shell(const struct station *s, int count, int low_y, int glass0, int glass1, int paint)
{
    int first = 0, i, k, v, end;

    for (i = 0; i < count; i++) {
        v = sr_vertex(-s[i].low, -low_y, s[i].z);
        sr_vertex(-s[i].belt, -s[i].belt_y, s[i].z), sr_vertex(-s[i].top, -s[i].top_y, s[i].z);
        sr_vertex(s[i].top, -s[i].top_y, s[i].z), sr_vertex(s[i].belt, -s[i].belt_y, s[i].z);
        sr_vertex(s[i].low, -low_y, s[i].z);
        if (i == 0) first = v;
    }
    for (i = 0; i + 1 < count; i++)
        for (k = 0; k < 5; k++) {
            int cabin = i >= glass0 && i < glass1, slope = i == glass0 || i == glass1 - 1;
            int color = cabin && (k == 1 || k == 3 || (k == 2 && slope)) ? GLASS : paint;
            v = first + i * 6 + k;
            sr_face(v, v + 1, v + 7, v + 6, color, 0, -low_y - 12, (s[i].z + s[i + 1].z) / 2);
        }
    for (end = 0; end < 2; end++) {
        v = first + end * (count - 1) * 6;
        sr_face(v, v + 1, v + 4, v + 5, paint, 0, -30, 0);
        sr_face(v + 1, v + 2, v + 3, v + 4, paint, 0, -30, 0);
    }
}

static void round_wheel(int x, int z, int r) /* ほかの車の車輪。外側の面だけ */
{
    int i, v = 0;
    for (i = 0; i < 8; i++) {
        int p = sr_vertex(x, -r + (sr_cos(i * 8192 + 4096) * r >> 14), z + (sr_sin(i * 8192 + 4096) * r >> 14));
        if (i == 0) v = p;
    }
    for (i = 1; i < 6; i += 2) sr_face(v, v + i, v + i + 1, v + i + 2, BLACK, 0, -r, z);
}

static void make_player(void)
{
    static const struct station body[] = {
        { -166, 62, 68, 60, 50, 58 }, { -152, 70, 74, 64, 56, 66 }, { -96, 74, 77, 60, 58, 70 },
        { -38, 72, 75, 46, 56, 92 }, { 12, 72, 74, 44, 54, 94 }, { 68, 73, 76, 58, 52, 60 },
        { 126, 71, 74, 58, 44, 48 }, { 158, 62, 66, 52, 32, 36 }, { 168, 54, 58, 48, 22, 26 } };
    int s, i;

    sr_model_begin(360, 220);
    for (s = -1; s <= 1; s += 2) { /* 小さな物を車体より先に */
        int a = s < 0 ? -60 : 26, b = s < 0 ? -26 : 60;
        upright(3, -169, a, b, -40, -50, SR_RGB(31, 3, 3), 1); /* 尾灯 */
        upright(3, -169, a + 4, b - 4, -43, -47, SR_RGB(31, 14, 10), 1);
        upright(3, -170, s * 40 - 9, s * 40 + 9, -14, -26, SR_RGB(16, 16, 17), 0); /* 排気管 */
        upright(3, -171, s * 40 - 6, s * 40 + 6, -16, -24, BLACK, 1);
        upright(2, 166, s * 42 - 13, s * 42 + 13, -28, -36, SR_RGB(31, 31, 28), 1); /* 前照灯 */
        sr_box(s * 52 - 3, -92, -150, s * 52 + 3, -62, -138, BLACK, BLACK); /* 羽根の柱 */
    }
    upright(3, -169, -20, 20, -34, -46, SR_RGB(25, 25, 22), 1); /* 番号板 */
    upright(3, -168, -62, 62, -12, -30, BLACK, 0);
    upright(2, 170, -40, 40, -12, -22, BLACK, 0);
    sr_box(-76, -98, -168, 76, -92, -134, BLACK, SR_RGB(5, 5, 6)); /* 羽根 */
    shell(body, 9, 12, 2, 5, SR_RGB(28, 4, 3));
    for (i = -1; i <= 1; i += 2) /* 白い帯 */
        sr_box(i * 14 - 6, -96, -36, i * 14 + 6, -93, 10, SR_RGB(28, 28, 27), SR_RGB(28, 28, 27));
    finish(M_PLAYER, 0);

    { /* 車輪。軸が Z なので、roll で回る */
        static const short tyre[][5] = { { -11, 0, 0, 29, 29 }, { 11, 0, 0, 29, 29 } };
        sr_model_begin(64, 40);
        for (s = -1; s <= 1; s += 2)
            for (i = 0; i < 3; i++) { /* 5本に見えるスポーク */
                int a = i * 10923, c = sr_cos(a) * 18 >> 14, n = sr_sin(a) * 18 >> 14;
                int v = sr_vertex(c - n / 5, n + c / 5, s * 13);
                sr_vertex(c + n / 5, n - c / 5, s * 13);
                sr_vertex(-c + n / 5, -n - c / 5, s * 13), sr_vertex(-c - n / 5, -n + c / 5, s * 13);
                sr_face(v, v + 1, v + 2, v + 3, SR_RGB(17, 17, 18), 0, 0, 0);
            }
        sr_loft(tyre, 2, 10, BLACK, BLACK);
        finish(M_WHEEL, 0);
    }
}

static void make_traffic(int n, int detail)
{
    static const struct station sedan[] = {
        { -165, 64, 68, 62, 44, 62 }, { -150, 70, 73, 64, 50, 68 }, { -98, 72, 74, 62, 54, 72 },
        { -62, 72, 74, 54, 54, 104 }, { 22, 72, 74, 54, 54, 106 }, { 70, 72, 74, 62, 52, 70 },
        { 140, 70, 72, 60, 46, 58 }, { 162, 60, 64, 54, 34, 42 } };
    static const struct station van[] = {
        { -170, 72, 76, 70, 60, 138 }, { -160, 74, 78, 72, 62, 144 }, { -90, 74, 78, 72, 62, 146 },
        { 20, 74, 78, 72, 62, 146 }, { 96, 74, 78, 70, 62, 138 }, { 150, 72, 76, 64, 56, 74 }, { 164, 66, 70, 60, 36, 48 } };
    static const struct station truck[] = {
        { -230, 80, 84, 82, 70, 216 }, { -226, 82, 86, 84, 70, 220 }, { 70, 82, 86, 84, 70, 220 },
        { 72, 78, 82, 78, 76, 168 }, { 150, 78, 82, 76, 76, 166 }, { 168, 78, 82, 74, 74, 90 }, { 176, 74, 78, 70, 30, 60 } };
    static const unsigned short paint[PAINTS] = {
        SR_RGB(25, 25, 26), SR_RGB(5, 8, 18), SR_RGB(27, 21, 3), SR_RGB(15, 16, 18), SR_RGB(26, 26, 25), SR_RGB(20, 23, 25) };
    int is_van = n == 4, is_truck = n == 5, back = is_truck ? -233 : is_van ? -173 : -168, s;

    sr_model_begin(200, 120);
    for (s = -1; s <= 1; s += 2) {
        int a = s < 0 ? -64 : 40, b = s < 0 ? -40 : 64;
        upright(3, back, a, b, -40, -56, SR_RGB(30, 3, 3), 1);
        upright(2, is_truck ? 178 : is_van ? 167 : 165, s * 44 - 12, s * 44 + 12, -34, -46, SR_RGB(31, 31, 27), 1);
        if (detail) {
            round_wheel(s * 77, is_truck ? 110 : 102, 27);
            round_wheel(s * 77, is_truck ? -150 : -104, 27);
        }
    }
    if (detail) upright(3, back, -22, 22, -30, -42, SR_RGB(24, 24, 22), 1);
    if (n == 2) sr_box(-18, -122, -28, 18, -106, -12, SR_RGB(31, 29, 18), SR_RGB(31, 29, 18)); /* タクシーの灯 */
    if (is_truck) shell(truck, 7, 22, 3, 6, paint[n]);
    else if (is_van) shell(van, 7, 16, 3, 5, paint[n]);
    else shell(sedan, 8, 14, 2, 5, paint[n]);
    finish((detail ? M_TRAFFIC : M_TRAFFIC_FAR) + n, 0);
}

int make_models(void)
{
    int i;

    for (i = 0; i < BLOCKS; i++) make_block(i, 1), make_block(i, 0);
    make_ground(0);
    make_ground(1); /* 街灯の位置もここで決まる */
    make_road_lights();
    make_player();
    for (i = 0; i < PAINTS; i++) make_traffic(i, 1), make_traffic(i, 0);
    return failures;
}
