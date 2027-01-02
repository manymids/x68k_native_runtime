/* 地形、機体、基地、空母、雲を起動時に作って登録する */
#include "world.h"

short heights[CELLS][CELLS];
unsigned char chunk_faces[CHUNKS * CHUNKS], chunk_trees[CHUNKS * CHUNKS];
short base_x, base_z, ship_x, ship_z, peak_x, peak_z;

#define DEEP 20000 /* 面を上へ向けるときの「内側」。ずっと下の点 */

static void flat(int x0, int z0, int x1, int z1, int y, int color, int glow)
{
    int v = sr_vertex(x0, y, z0);
    sr_vertex(x1, y, z0), sr_vertex(x1, y, z1), sr_vertex(x0, y, z1);
    (glow ? sr_face_glow : sr_face)(v, v + 1, v + 2, v + 3, color, 0, DEEP, 0);
}

/* ---- 地形 ------------------------------------------------------------ */
static int hash(int x, int z, int salt)
{
    unsigned long n = (unsigned long)x * 374761393UL + (unsigned long)z * 668265263UL
                    + (unsigned long)salt * 974634777UL;
    n = (n ^ n >> 13) * 1274126177UL;
    return (n ^ n >> 16) & 255;
}

/* 一周に count 個の格子を持つ、なめらかな乱数。0-255 */
static int noise(int x, int z, int count, int salt)
{
    int step = CELLS / count, gx = x / step, gz = z / step;
    int fx = x % step * 256 / step, fz = z % step * 256 / step;
    int nx = (gx + 1) % count, nz = (gz + 1) % count, top, bottom;

    fx = fx * fx * (768 - 2 * fx) >> 16;
    fz = fz * fz * (768 - 2 * fz) >> 16;
    top = hash(gx, gz, salt) * (256 - fx) + hash(nx, gz, salt) * fx;
    bottom = hash(gx, nz, salt) * (256 - fx) + hash(nx, nz, salt) * fx;
    return ((top >> 8) * (256 - fz) + (bottom >> 8) * fz) >> 8;
}

#define WRAP(n) ((n) & (CELLS - 1))

int height_at(int x, int z)
{
    int cx = WRAP(x >> 7), cz = WRAP(z >> 7), fx = x & 127, fz = z & 127;
    int a = heights[cz][cx], b = heights[cz][WRAP(cx + 1)];
    int c = heights[WRAP(cz + 1)][cx], d = heights[WRAP(cz + 1)][WRAP(cx + 1)];

    if (a < 0) a = 0;
    if (b < 0) b = 0;
    if (c < 0) c = 0;
    if (d < 0) d = 0;
    return ((a * (128 - fx) + b * fx) * (128 - fz) + (c * (128 - fx) + d * fx) * fz) >> 14;
}

void make_world(void)
{
    int x, z, i, j, best;

    for (z = 0; z < CELLS; z++)
        for (x = 0; x < CELLS; x++) {
            int h = (noise(x, z, 4, 11) * 9 + noise(x, z, 8, 5) * 4
                     + noise(x, z, 16, 3) * 2 + noise(x, z, 32, 7)) / 16 - 122;
            if (h > 0) h = h * 3 + h * h / 7 + (noise(x, z, 32, 9) - 128) * h / 160;
            heights[z][x] = h;
        }
    /* 基地は低くて平らな陸に、空母はいちばん広い海に置く */
    best = 0x7FFFFFFF;
    for (z = 0; z < CELLS; z++)
        for (x = 0; x < CELLS; x++) {
            int cost = 0;
            for (j = -2; j <= 2; j++)
                for (i = -5; i <= 5; i++) {
                    int h = heights[WRAP(z + j)][WRAP(x + i)] - 24;
                    cost += h < 0 ? -h * 4 : h;
                }
            if (cost < best) best = cost, base_x = x, base_z = z;
        }
    for (j = -4; j <= 4; j++)
        for (i = -7; i <= 7; i++) {
            short *h = &heights[WRAP(base_z + j)][WRAP(base_x + i)];
            int ai = (i < 0 ? -i : i) - 5, aj = (j < 0 ? -j : j) - 2;
            int away = ai > aj ? ai : aj;
            if (away <= 0) *h = 24;
            else if (away == 1) *h = (*h + 48) / 3;
            else *h = (*h * 2 + 24) / 3;
        }
    best = 0x7FFFFFFF;
    for (z = 0; z < CELLS; z++)
        for (x = 0; x < CELLS; x++) {
            int cost = 0;
            for (j = -5; j <= 5; j += 1)
                for (i = -5; i <= 5; i += 1) {
                    int h = heights[WRAP(z + j)][WRAP(x + i)];
                    cost += h > -4 ? 200 : h;
                }
            if (cost < best) best = cost, ship_x = x, ship_z = z;
        }
    best = 0;
    for (z = 0; z < CELLS; z++)
        for (x = 0; x < CELLS; x++)
            if (heights[z][x] > best) best = heights[z][x], peak_x = x, peak_z = z;
}

static int tint(int r, int g, int b, int change)
{
    r += change, g += change, b += change;
    if (r < 0) r = 0;
    if (g < 0) g = 0;
    if (b < 0) b = 0;
    if (r > 31) r = 31;
    if (g > 31) g = 31;
    if (b > 31) b = 31;
    return SR_RGB(r, g, b);
}

static int blend3(const unsigned char *a, const unsigned char *b, int t, int change)
{
    return tint(a[0] + (b[0] - a[0]) * t / 64, a[1] + (b[1] - a[1]) * t / 64,
                a[2] + (b[2] - a[2]) * t / 64, change);
}

static int ground_color(int h, int slope, int x, int z, int salt)
{
    static const unsigned char shallow[3] = { 7, 20, 21 }, deep[3] = { 2, 7, 14 };
    int n = hash(x, z, salt), change = (n & 3) - 1;

    if (h <= 0) { /* 深いほど暗く */
        int t = -h * 5;
        if (t > 64) t = 64;
        return blend3(shallow, deep, t, 0) + ((n & 7) - 3 > 0 ? 0x0021 : (n & 8) ? 0x0020 : 0);
    }
    if (h < 14) return tint(26, 24, 17, change);
    if (h > 430 + (n >> 1)) return tint(28, 29, 30, change); /* 雪 */
    if (slope > 150 || h > 330) return tint(15, 14, 12, change);
    if (slope > 95) return tint(13, 14, 9, change);
    if (noise(x, z, 16, 21) > 128) return tint(5, 11, 4, change); /* 森 */
    return noise(x, z, 32, 31) > 150 ? tint(15, 17, 8, change) : tint(9, 15, 5, change);
}

static void make_chunk(int cx, int cz)
{
    int x, z, count = 0;

    sr_model_begin(81, 128); /* 原点は区画の中央 */
    for (z = 0; z <= CHUNK_CELLS; z++)
        for (x = 0; x <= CHUNK_CELLS; x++) {
            int wx = WRAP(cx * CHUNK_CELLS + x), wz = WRAP(cz * CHUNK_CELLS + z);
            int h = heights[wz][wx];
            /* 海は小さく波打たせて、面ごとの明るさを変える */
            sr_vertex(x * CELL - CHUNK / 2, h > 0 ? -h : h < -6 ? (hash(wx, wz, 77) & 15) - 6 : 0,
                      z * CELL - CHUNK / 2);
        }
    for (z = 0; z < CHUNK_CELLS; z++)
        for (x = 0; x < CHUNK_CELLS; x++) {
            int wx = cx * CHUNK_CELLS + x, wz = cz * CHUNK_CELLS + z;
            int a = heights[wz][wx], b = heights[wz][WRAP(wx + 1)];
            int c = heights[WRAP(wz + 1)][WRAP(wx + 1)], d = heights[WRAP(wz + 1)][wx];
            int v = z * 9 + x, bend = a + c - b - d, low = a, high = a;

            if (b < low) low = b;
            if (c < low) low = c;
            if (d < low) low = d;
            if (b > high) high = b;
            if (c > high) high = c;
            if (d > high) high = d;
            if (high > 0 && (bend > 20 || bend < -20)) {
                sr_face(v, v + 1, v + 10, -1, ground_color((a + b + c) / 3, high - low, wx, wz, 1), 0, DEEP, 0);
                sr_face(v, v + 10, v + 9, -1, ground_color((a + c + d) / 3, high - low, wx, wz, 2), 0, DEEP, 0);
                count += 2;
            } else {
                sr_face(v, v + 1, v + 10, v + 9,
                        ground_color((a + b + c + d) / 4, high - low, wx, wz, 1), 0, DEEP, 0);
                count++;
            }
        }
    chunk_faces[cz * CHUNKS + cx] = count;
    sr_model_end(M_TERRAIN + cz * CHUNKS + cx, 0);
}

/* 森に木を立てる。四角すいの側面だけ */
static int make_trees(int cx, int cz, int id)
{
    enum { MOST = 44 };
    int n = 0, tries;

    sr_model_begin(MOST * 5, MOST * 4);
    for (tries = 0; tries < 260 && n < MOST; tries++) {
        int x = rnd() % CHUNK, z = rnd() % CHUNK;
        int wx = cx * CHUNK + x, wz = cz * CHUNK + z, h = height_at(wx, wz);
        int gx = wx >> 7, gz = wz >> 7, tall = 15 + (rnd() & 11), wide = 5 + (rnd() & 3), v, i;
        int ax = WRAP(gx - base_x + 6), az = WRAP(gz - base_z + 3);

        if (h < 18 || h > 300 || (ax < 12 && az < 6) || noise(gx, gz, 16, 21) <= 118) continue;
        x -= CHUNK / 2, z -= CHUNK / 2;
        v = sr_vertex(x - wide, 4 - h, z - wide);
        sr_vertex(x + wide, 4 - h, z - wide);
        sr_vertex(x + wide, 4 - h, z + wide);
        sr_vertex(x - wide, 4 - h, z + wide);
        sr_vertex(x, -h - tall, z);
        for (i = 0; i < 4; i++)
            sr_face(v + i, v + (i + 1) % 4, v + 4, -1, tint(4, 9, 3, (n & 3) - 1), x, -h, z);
        n++;
    }
    return n >= 8 && sr_model_end(id, 0) == SR_OK;
}

/* ---- 機体 ------------------------------------------------------------ */
/* 長さ約 500。機首が +Z、上が -Y、右が +X */
/* エンジンの口やノズルを色の付いた面でふさぐ。first は断面のはじめの頂点 */
static void plug(int first, int sides, int color, int glow, int x, int z)
{
    int k;
    for (k = 1; k + 2 < sides; k += 2)
        (glow ? sr_face_glow : sr_face)(first, first + k, first + k + 1, first + k + 2, color, x, 0, z);
}

/* 翼: 前縁と後縁の4点に厚みを付ける。along が 1 なら厚みは X 方向(垂直尾翼) */
static void wing(const short p[4][3], int root, int tip, int along, int upper, int lower)
{
    static const unsigned char side[6][4] = {
        { 0, 1, 2, 3 }, { 4, 5, 6, 7 }, { 0, 1, 5, 4 }, { 1, 2, 6, 5 }, { 2, 3, 7, 6 }, { 3, 0, 4, 7 } };
    int first = 0, i, x = 0, y = 0, z = 0;

    for (i = 0; i < 8; i++) {
        const short *q = p[i & 3];
        int t = (i & 3) == 0 || (i & 3) == 3 ? root : tip;
        int s = i < 4 ? -t : t, v = sr_vertex(q[0] + (along ? s : 0), q[1] + (along ? 0 : s), q[2]);
        if (i == 0) first = v;
    }
    for (i = 0; i < 4; i++) x += p[i][0], y += p[i][1], z += p[i][2];
    for (i = 0; i < 6; i++)
        sr_face(first + side[i][0], first + side[i][1], first + side[i][2], first + side[i][3],
                i == 1 ? lower : upper, x / 4, y / 4, z / 4);
}

static void mirrored(const short p[4][3], int root, int tip, int along, int upper, int lower)
{
    short q[4][3];
    int i;

    wing(p, root, tip, along, upper, lower);
    for (i = 0; i < 4; i++) q[i][0] = -p[i][0], q[i][1] = p[i][1], q[i][2] = p[i][2];
    wing((const short (*)[3])q, root, tip, along, upper, lower);
}

#define GRAY SR_RGB(19, 21, 23)
#define GRAY_DARK SR_RGB(14, 16, 18)
#define GRAY_LIGHT SR_RGB(24, 26, 27)

static void make_fighter(void)
{
    static const short body[][5] = {
        { 268, 0, 5, 1, 1 }, { 236, 0, 4, 9, 9 }, { 190, 0, 1, 17, 17 }, { 140, 0, -3, 22, 24 },
        { 80, 0, -4, 25, 28 }, { 20, 0, -4, 30, 26 }, { -60, 0, -3, 36, 22 },
        { -150, 0, -2, 34, 17 }, { -215, 0, -1, 14, 9 } };
    static const short canopy[][5] = {
        { 182, 0, -14, 3, 3 }, { 158, 0, -20, 10, 13 }, { 126, 0, -23, 13, 19 },
        { 92, 0, -24, 12, 17 }, { 52, 0, -24, 5, 8 } };
    static const short inner[4][3] = { { 42, -5, 48 }, { 128, -3, -44 }, { 128, -3, -128 }, { 42, -5, -132 } };
    static const short outer[4][3] = { { 128, -3, -44 }, { 198, 0, -112 }, { 198, 0, -142 }, { 128, -3, -128 } };
    static const short strake[4][3] = { { 20, -7, 130 }, { 46, -6, 44 }, { 46, -6, 10 }, { 20, -7, 10 } };
    static const short stab[4][3] = { { 46, 0, -150 }, { 112, 2, -212 }, { 112, 2, -246 }, { 46, 0, -222 } };
    static const short fin[4][3] = { { 42, -16, -92 }, { 54, -98, -182 }, { 54, -98, -222 }, { 42, -16, -206 } };
    int side, v;

    sr_model_begin(400, 420);
    sr_tube(body, 9, 8, GRAY, GRAY_LIGHT);
    sr_tube(canopy, 5, 6, SR_RGB(5, 10, 14), SR_RGB(5, 10, 14));
    for (side = -1; side <= 1; side += 2) {
        /* 空気取り入れ口からノズルまで */
        short engine[][5] = {
            { 74, 41 * side, 3, 15, 20 }, { 0, 38 * side, 2, 18, 20 }, { -110, 33 * side, 1, 21, 19 },
            { -200, 27 * side, 0, 20, 18 } };
        short nozzle[][5] = {
            { -200, 27 * side, 0, 18, 17 }, { -232, 26 * side, 0, 16, 15 }, { -250, 26 * side, 0, 12, 12 } };
        short front[][5] = { { 73, 41 * side, 3, 14, 19 }, { 75, 41 * side, 3, 13, 18 } };
        short missile[][5] = {
            { 12, 96 * side, 12, 1, 1 }, { 0, 96 * side, 12, 4, 4 }, { -78, 96 * side, 12, 4, 4 } };
        short tip[][5] = {
            { -62, 200 * side, 0, 1, 1 }, { -76, 200 * side, 0, 3, 3 }, { -152, 200 * side, 0, 3, 3 } };

        sr_tube(engine, 4, 8, GRAY, GRAY_LIGHT);
        v = sr_tube(front, 2, 8, SR_RGB(2, 2, 3), SR_RGB(2, 2, 3));
        plug(v + 8, 8, SR_RGB(2, 2, 3), 0, 41 * side, 0);
        v = sr_tube(nozzle, 3, 8, SR_RGB(8, 8, 9), SR_RGB(7, 7, 8));
        plug(v + 16, 8, SR_RGB(31, 18, 6), 1, 26 * side, 0); /* 燃焼の光 */
        sr_tube(missile, 3, 4, SR_RGB(27, 28, 28), SR_RGB(27, 28, 28));
        sr_tube(tip, 3, 4, SR_RGB(27, 28, 28), SR_RGB(27, 28, 28));
    }
    mirrored(strake, 3, 2, 0, GRAY, GRAY_LIGHT);
    mirrored(inner, 5, 3, 0, GRAY, GRAY_LIGHT);
    mirrored(outer, 3, 1, 0, GRAY_DARK, GRAY_LIGHT);
    mirrored(stab, 3, 1, 0, GRAY_DARK, GRAY_LIGHT);
    mirrored(fin, 3, 1, 1, GRAY, GRAY_DARK);
    sr_model_end(M_FIGHTER, 0);

    /* 影: 上から見た形だけ */
    sr_model_begin(20, 4);
    sr_vertex(0, 0, 268), sr_vertex(24, 0, 80), sr_vertex(50, 0, -200), sr_vertex(0, 0, -240);
    sr_vertex(-50, 0, -200), sr_vertex(-24, 0, 80);
    sr_face_glow(0, 1, 2, 3, 0, 0, 100, 0);
    sr_face_glow(0, 3, 4, 5, 0, 0, 100, 0);
    sr_vertex(42, 0, 48), sr_vertex(198, 0, -112), sr_vertex(198, 0, -142), sr_vertex(42, 0, -132);
    sr_vertex(-42, 0, 48), sr_vertex(-198, 0, -112), sr_vertex(-198, 0, -142), sr_vertex(-42, 0, -132);
    sr_face_glow(6, 7, 8, 9, 0, 0, 100, 0);
    sr_face_glow(10, 11, 12, 13, 0, 0, 100, 0);
    sr_model_end(M_SHADOW, 1);
}

/* ---- 基地(原点は滑走路の中央)と空母 ------------------------------------ */
static void make_base(void)
{
    int i;

    sr_model_begin(700, 420);
    for (i = -8; i < 8; i++) flat(i * 72, -24, i * 72 + 72, 24, -3, SR_RGB(8, 8, 9), 0);
    for (i = -8; i < 8; i++) flat(i * 72 + 16, -1, i * 72 + 52, 2, -5, SR_RGB(27, 27, 26), 0);
    for (i = 0; i < 4; i++) { /* 両端のしま模様 */
        flat(-568, -19 + i * 10, -530, -14 + i * 10, -5, SR_RGB(27, 27, 26), 0);
        flat(530, -19 + i * 10, 568, -14 + i * 10, -5, SR_RGB(27, 27, 26), 0);
    }
    for (i = -5; i < 5; i++) flat(i * 72, 62, i * 72 + 72, 82, -3, SR_RGB(11, 11, 11), 0);
    flat(-360, 24, -336, 62, -3, SR_RGB(11, 11, 11), 0);
    flat(336, 24, 360, 62, -3, SR_RGB(11, 11, 11), 0);
    flat(-200, 82, 200, 150, -3, SR_RGB(15, 15, 14), 0);
    for (i = 0; i < 4; i++) /* 格納庫 */
        sr_box(-190 + i * 62, -26, 152, -140 + i * 62, 4, 196, SR_RGB(18, 19, 18), SR_RGB(12, 15, 14));
    sr_box(84, -58, 156, 98, 4, 170, SR_RGB(25, 25, 24), SR_RGB(20, 20, 20)); /* 管制塔 */
    sr_box(80, -70, 152, 102, -58, 174, SR_RGB(6, 12, 15), SR_RGB(24, 24, 24));
    sr_box(112, -16, 152, 196, 4, 180, SR_RGB(24, 23, 20), SR_RGB(16, 15, 15));
    for (i = 0; i < 22; i++) { /* 町 */
        int x = -420 + i % 11 * 76 + (rnd() & 31), z = 226 + i / 11 * 62 + (rnd() & 15);
        int tall = 12 + (rnd() & 15) + (i % 5 == 0 ? 24 : 0), wall = 20 + (rnd() & 7);
        sr_box(x, -tall, z, x + 22 + (rnd() & 15), 6, z + 20 + (rnd() & 15),
            SR_RGB(wall, wall - 1, wall - 3), i & 1 ? SR_RGB(17, 9, 6) : SR_RGB(14, 14, 15));
    }
    sr_model_end(M_BASE, 0);
}

static void make_carrier(void)
{
    /* 進む向きが +Z。全長 420 */
    static const short hull[][5] = {
        { 222, 0, -8, 3, 10 }, { 170, 0, -6, 20, 14 }, { 90, 0, -5, 27, 16 },
        { -150, 0, -5, 27, 16 }, { -200, 0, -5, 23, 14 } };
    int i;

    sr_model_begin(160, 120);
    sr_tube(hull, 5, 8, SR_RGB(13, 15, 17), SR_RGB(11, 12, 14));
    sr_box(-36, -23, -204, 33, -19, 120, SR_RGB(12, 14, 16), SR_RGB(9, 9, 10));
    sr_box(-20, -23, 120, 20, -19, 208, SR_RGB(12, 14, 16), SR_RGB(9, 9, 10));
    for (i = 0; i < 7; i++) flat(-3, -190 + i * 56, 0, -160 + i * 56, -25, SR_RGB(28, 28, 24), 0);
    sr_box(20, -46, -40, 32, -23, 14, SR_RGB(16, 18, 20), SR_RGB(14, 15, 17));
    sr_box(21, -58, -24, 30, -46, 0, SR_RGB(17, 19, 21), SR_RGB(14, 15, 17));
    sr_box(25, -84, -12, 27, -58, -10, SR_RGB(10, 11, 12), SR_RGB(10, 11, 12));
    flat(-60, -520, -8, -196, 0, SR_RGB(9, 16, 20), 1); /* 航跡 */
    flat(8, -520, 60, -196, 0, SR_RGB(9, 16, 20), 1);
    sr_model_end(M_CARRIER, 0);
}

/* ---- 雲: うすい円を重ねたもの。半透明で描く ------------------------------- */
static void make_cloud(int id)
{
    int p, ring, k;

    sr_model_begin(7 * 2 * 10, 7 * 2 * 4);
    for (p = 0; p < 7; p++) {
        int x = (p - 3) * 78 + (int)(rnd() & 63) - 32, wide = 78 + (rnd() & 63);
        int far = p < 3 ? 3 - p : p - 3, y = far * 14 - (int)(rnd() & 31);
        int high = 74 - far * 12 + (rnd() & 15), light = 31 - (p & 1) * 2;

        for (ring = 0; ring < 2; ring++) {
            int first = 0, w = ring ? wide * 2 / 3 : wide, h = ring ? high * 2 / 3 : high;
            for (k = 0; k < 10; k++) {
                long s = sr_sin(k * 6553), c = sr_cos(k * 6553);
                long up = s < 0 ? h : h / 2; /* 底は平ら */
                int v = sr_vertex(x + (w * c >> 14), y + (up * s >> 14) - ring * 8, p * 6);
                if (k == 0) first = v;
            }
            for (k = 1; k < 9; k += 2)
                sr_face_glow(first, first + k, first + k + 1, first + k + 2,
                             SR_RGB(light - (k < 4 ? 4 : 0), light - (k < 4 ? 3 : 0), 31 - (k < 4)), x, y, 1000);
        }
    }
    sr_model_end(id, 1);
}

void make_models(void)
{
    int x, z, id = M_TREES;

    for (z = 0; z < CHUNKS; z++)
        for (x = 0; x < CHUNKS; x++) {
            make_chunk(x, z);
            if (id < 128 && make_trees(x, z, id)) chunk_trees[z * CHUNKS + x] = id++;
        }
    make_fighter();
    make_base();
    make_carrier();
    make_cloud(M_CLOUD);
    make_cloud(M_CLOUD2);
    make_cloud(M_CLOUD3);
}
