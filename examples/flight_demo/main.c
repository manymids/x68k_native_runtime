/*
 * 戦闘機で海と山の上を飛ぶデモ(serenity ライブラリを使用)
 * X68030 と Serenity 拡張が必要(xnr: --cpu 68030 --ext sylvia,olivia)
 *
 *   はじめは自動で飛ぶ。矢印キーを押すと手動になる
 *   左右: 傾けて曲がる   下: 機首上げ   上: 機首下げ
 *   A: 自動に戻す   SPACE: 視点(追いかける、操縦席、外から)   ESC: 終了
 *
 * Olivia: 空、地形、海、木、基地、空母、機体、影、雲、翼端の雲
 * Sylvia: 太陽の光、水面のきらめき、噴射の炎、水しぶき、計器
 *
 * 世界の上下左右はつながっている。座標は 16.16 で、自機を原点にして渡す。
 */
#include <stdio.h>
#include <x68k/iocs.h>
#include "world.h"

#define SCREEN 512
#define CENTER 256
#define FOCAL 382
#define NEAR_Z 4
#define FAR_Z 3500
#define HAZE SR_RGB(21, 25, 28)
#define WORLD_MASK 0x1FFFFFFFL /* WORLD の 16.16 */
#define SPEED 7
#define CRAFT_SCALE 13 /* 機体の縮尺、1/256 */
#define MATE_X 27 /* 僚機の位置(右、下、前) */
#define MATE_Y 2
#define MATE_Z 30
#define GLINTS 90
#define TRAIL 14
#define SPRAY 20
#define CLOUDS 14

/* スプライトの絵の番号 */
enum { I_GLOW = 1, I_FLAME, I_FLARE, I_SPARK, I_PUFF, I_LADDER, I_MARK };
enum { CHASE, COCKPIT, OUTSIDE, VIEWS };

static const short sun[3] = { -6330, -6664, -13560 }; /* 太陽の方向、Q14 */
#define SUN_YAW SR_DEG(205)
#define SUN_HEIGHT SR_DEG(24)

/* sr_project でまとめて変換する点の並び */
enum {
    P_SUN, P_JET, P_TIPS = P_JET + 4, P_TRAIL = P_TIPS + 2, P_SPRAY = P_TRAIL + TRAIL * 2,
    P_GLINT = P_SPRAY + SPRAY, POINTS = P_GLINT + GLINTS
};

static unsigned short seed = 0xACE1;

static struct sr_point points[POINTS];
static struct sr_dot dots[POINTS];
static long world[3][3]; /* 自機の向き。列が右、下、前(Q14) */
static long cam[3][3], eye[3];

static long pos_x, pos_z, pos_y; /* 16.16。pos_y は高さ(上が正) */
static int yaw, pitch, roll, cam_yaw, cam_roll, cam_pitch;
static int look_yaw; /* 今の視点の向き */
static int view, automatic = 1, view_locked, goal;
static unsigned long tick;

static long glint_x[GLINTS], glint_z[GLINTS];
static long trail[TRAIL][2][3];
static int trail_on[TRAIL], trail_at;
static long spray[SPRAY][3];
static short spray_age[SPRAY];
static long cloud_x[CLOUDS], cloud_z[CLOUDS];
static short cloud_y[CLOUDS];
static int sun_light;
static char hud[4][40];

unsigned short rnd(void)
{
    seed ^= seed << 7;
    seed ^= seed >> 9;
    seed ^= seed << 8;
    return seed;
}

/* つながった世界での近いほうの差 */
static long away(long a, long b) { return (long)((unsigned long)(a - b) << 3) >> 3; }

static int limit(int value, int most)
{
    return value > most ? most : value < -most ? -most : value;
}

#define MUL(a, b) ((a) * (b) >> 14)

/* ---- Sylvia の絵 ------------------------------------------------------ */
static unsigned short glow[128 * 128], flame[32 * 32], flare[64 * 64], spark[8 * 8], puff[32 * 32];
static unsigned short ladder[128 * 2], mark[32 * 16];

#define GREEN SR_RGB(8, 31, 12)

static int top31(int n) { return n > 31 ? 31 : n < 0 ? 0 : n; }

/* 中心が明るい円。light は 0-31 */
static int round_light(int x, int y, int side)
{
    long dx = x * 2 - side + 1, dy = y * 2 - side + 1;
    long left = 1024 - (dx * dx + dy * dy) * 1024 / ((long)side * side);
    return left <= 0 ? 0 : (left * left >> 10) * left * 31 >> 20;
}

static void make_pictures(void)
{
    int x, y;

    for (y = 0; y < 64; y++)
        for (x = 0; x < 64; x++) {
            int dx = x * 2 - 63, dy = y * 2 - 63;
            int far = dx * dx + dy * dy, ring = far > 2500 && far < 3800;
            flare[y * 64 + x] = ring ? SR_RGB(2, 4, 3) : far <= 2500 ? SR_RGB(1, 2, 2) : 0;
        }
    for (y = 0; y < 128; y++)
        for (x = 0; x < 128; x++) {
            int l = round_light(x, y, 128);
            glow[y * 128 + x] = SR_RGB(l, l * 29 / 31, l * 23 / 31);
        }
    for (y = 0; y < 32; y++)
        for (x = 0; x < 32; x++) {
            int l = round_light(x, y, 32);
            flame[y * 32 + x] = SR_RGB(top31(l + l / 3), top31(l * 5 / 8), top31(l * l / 62));
            l /= 2;
            puff[y * 32 + x] = SR_RGB(l, l, l);
        }
    for (y = 0; y < 8; y++)
        for (x = 0; x < 8; x++) {
            int l = round_light(x, y, 8);
            spark[y * 8 + x] = SR_RGB(l, l, l * 7 / 8);
        }
    for (x = 0; x < 128; x++)
        ladder[x] = ladder[128 + x] = x < 44 || x >= 84 ? GREEN : 0;
    for (y = 0; y < 16; y++)
        for (x = 0; x < 32; x++) {
            int dx = x - 16, dy = y - 8, far = dx * dx + dy * dy;
            mark[y * 32 + x] = (far >= 20 && far <= 32) || (y == 8 && (x < 11 || x > 21))
                               || (x == 16 && y < 3) ? GREEN : 0;
        }
    sr_image(I_GLOW, 128, 128, glow);
    sr_image(I_FLAME, 32, 32, flame);
    sr_image(I_FLARE, 64, 64, flare);
    sr_image(I_SPARK, 8, 8, spark);
    sr_image(I_PUFF, 32, 32, puff);
    sr_image(I_LADDER, 128, 2, ladder);
    sr_image(I_MARK, 32, 16, mark);
}

/* 中心 (x,y) に、size ドットの大きさで加算して描く */
static void light(int id, int side, int x, int y, int size, int alpha)
{
    if (size > 0 && alpha >= 4) sr_sprite_ex(id, x, y, size * 256 / side, size * 256 / side, 0, alpha, 1);
}

/* ---- 飛ぶ ------------------------------------------------------------ */
static void fly(int keys)
{
    long dx, dz, fx = sr_sin(yaw), fz = sr_cos(yaw);
    int x = pos_x >> 16, z = pos_z >> 16, ground, want_roll = 0, want_pitch = 0;

    if (keys & 0x78) automatic = 0;
    if (automatic) {
        int goals[4][3], far, side, ahead, high = 0, i, aim;
        goals[0][0] = ship_x * CELL, goals[0][1] = ship_z * CELL, goals[0][2] = 62;
        goals[1][0] = peak_x * CELL, goals[1][1] = peak_z * CELL, goals[1][2] = 130;
        goals[2][0] = base_x * CELL, goals[2][1] = base_z * CELL, goals[2][2] = 85;
        goals[3][0] = ship_x * CELL + 2400, goals[3][1] = ship_z * CELL + 2400, goals[3][2] = 40;
        dx = away(SR_FIX(goals[goal][0]), pos_x) >> 16;
        dz = away(SR_FIX(goals[goal][1]), pos_z) >> 16;
        far = (dx < 0 ? -dx : dx) + (dz < 0 ? -dz : dz);
        side = MUL(dx, fz) - MUL(dz, fx);
        ahead = MUL(dx, fx) + MUL(dz, fz);
        if (far < 620 || (far < 1500 && ahead < 0)) goal = (goal + 1) & 3;
        want_roll = far > 0 ? limit(side * 22000 / far, 11800) : 0;
        if (ahead < 0) want_roll = side < 0 ? -11800 : 11800;
        for (i = 0; i <= 8; i++) { /* 先の地面のいちばん高い所 */
            int h = height_at(x + (fx * i * 130 >> 14), z + (fz * i * 130 >> 14));
            if (h > high) high = h;
        }
        aim = high + (high > 8 && goals[goal][2] < 85 ? 85 : goals[goal][2]);
        want_pitch = limit((aim - (int)(pos_y >> 16)) * 42, 4200);
        roll += limit((want_roll - roll) / 14, 420);
        pitch += limit((want_pitch - pitch) / 12, 190);
    } else {
        if (keys & 0x08) roll -= 420;
        else if (keys & 0x20) roll += 420;
        else roll -= roll / 40;
        if (keys & 0x40) pitch += 170;
        else if (keys & 0x10) pitch -= 170;
        else pitch -= pitch / 60;
        roll = limit(roll, 14500);
        pitch = limit(pitch, 8000);
    }
    yaw = (yaw + (sr_sin(roll) * 118 >> 14)) & 0xFFFF;
    sr_rotation(world, yaw, pitch, roll);
    pos_x = (pos_x + world[0][2] * SPEED * 4) & WORLD_MASK;
    pos_z = (pos_z + world[2][2] * SPEED * 4) & WORLD_MASK;
    pos_y -= world[1][2] * SPEED * 4;
    ground = height_at(pos_x >> 16, pos_z >> 16) + 14; /* ぶつからない */
    if (pos_y < SR_FIX(ground)) {
        pos_y = SR_FIX(ground);
        if (pitch < 600) pitch += 400;
    }
    if (pos_y > SR_FIX(1500)) pos_y = SR_FIX(1500);
}

/* ---- 視点 ------------------------------------------------------------ */
static void look(void)
{
    int r, back = 0, up = 0, look_pitch = pitch, look_roll = roll, low;

    cam_yaw += (short)(yaw - cam_yaw) / 7;
    cam_pitch += (pitch - cam_pitch) / 7;
    cam_roll += (roll * 5 / 8 - cam_roll) / 9;
    look_yaw = yaw;
    if (view == CHASE) {
        look_yaw = cam_yaw, look_pitch = cam_pitch - 500, look_roll = cam_roll;
        back = 44, up = 9;
    } else if (view == OUTSIDE) {
        look_yaw = yaw + 20000 + (tick % 1400) * 30, look_pitch = -1300, look_roll = 0;
        back = 46;
    }
    sr_rotation(cam, look_yaw, look_pitch, look_roll);
    for (r = 0; r < 3; r++) /* 自機から見た目の位置、16.16 */
        eye[r] = (-cam[r][2] * back - cam[r][1] * up) * 4;
    low = height_at((pos_x + eye[0]) >> 16, (pos_z + eye[2]) >> 16) + 8;
    if (view == OUTSIDE && pos_y - eye[1] < SR_FIX(low)) eye[1] = pos_y - SR_FIX(low);
    sr_camera(eye[0], eye[1], eye[2], look_yaw, look_pitch, look_roll);
}

/* ---- 空 -------------------------------------------------------------- */
/* 地平線から上へ、かすみから青へ */
static unsigned short sky[32];

static void make_sky(void)
{
    static const unsigned char keys[5][3] = {
        { 21, 25, 28 }, { 17, 23, 29 }, { 11, 18, 28 }, { 6, 12, 24 }, { 3, 7, 18 } };
    int i;

    for (i = 0; i < 32; i++) {
        int scaled = i * 128 / 31, k = scaled >> 5 > 3 ? 3 : scaled >> 5, t = scaled - k * 32; /* 0-128 を4区間に */
        const unsigned char *u = keys[k];
        sky[i] = (u[0] * 32 + (u[3] - u[0]) * t) >> 5 << 11
               | (u[1] * 64 + (u[4] - u[1]) * 2 * t) >> 5 << 5
               | (u[2] * 32 + (u[5] - u[2]) * t) >> 5;
    }
}

static void draw_sky(void)
{
    const struct sr_dot *s = &dots[P_SUN];
    int i, k;

    sr_sky_bands(sky, 32, 17);
    if (!s->depth) return;
    for (i = 1; i < 11; i += 2) { /* 太陽の円。12 角形を四角形5枚で */
        short x[4], y[4];
        for (k = 0; k < 4; k++) {
            int a = (k == 0 ? 0 : i + k - 1) * 5461;
            x[k] = s->x + (sr_cos(a) * 13 >> 14);
            y[k] = s->y + (sr_sin(a) * 13 >> 14);
        }
        sr_shape(x, y, SR_RGB(31, 31, 28), 255, 0);
    }
}

/* ---- 物 -------------------------------------------------------------- */
/* 世界の区画 i の中央を、自機から見た位置にする */
static struct sr_object chunk_at(int i)
{
    struct sr_object o = { .x = away(SR_FIX((i % CHUNKS) * CHUNK + CHUNK / 2), pos_x), .y = pos_y,
                           .z = away(SR_FIX((i / CHUNKS) * CHUNK + CHUNK / 2), pos_z) };
    return o;
}

static void draw_land(void)
{
    static short order[64], depths[64];
    int n = 0, i, j, total = 0;
    struct sr_object o;

    for (i = 0; i < CHUNKS * CHUNKS; i++) {
        long depth;
        o = chunk_at(i);
        depth = sr_visible(M_TERRAIN + i, &o);
        if (depth == SR_HIDDEN) continue;
        for (j = n++; j > 0 && depths[j - 1] > depth; j--)
            depths[j] = depths[j - 1], order[j] = order[j - 1];
        depths[j] = depth, order[j] = i;
    }
    /* 近い順に、全体で 2048 面に収まるまで。木は近い所だけ */
    for (j = 0; j < n && total < 1280; j++) {
        o = chunk_at(order[j]);
        sr_draw_object(M_TERRAIN + order[j], &o);
        total += chunk_faces[order[j]];
    }
    for (j = 0; j < n && total < 1450 && depths[j] < 1500; j++)
        if (chunk_trees[order[j]]) {
            o = chunk_at(order[j]);
            sr_draw_object(chunk_trees[order[j]], &o);
            total += 88;
        }
    sr_draw(M_BASE, away(SR_FIX(base_x * CELL), pos_x), pos_y - SR_FIX(24), away(SR_FIX(base_z * CELL), pos_z), 0);
    sr_draw(M_CARRIER, away(SR_FIX(ship_x * CELL), pos_x), pos_y - SR_FIX(7), away(SR_FIX(ship_z * CELL), pos_z), 9000);
}

/* 機体を、自機の向きで (right, down, front) ずらして描く */
static void draw_craft(int right, int down, int front)
{
    struct sr_object o = {
        .x = (world[0][0] * right + world[0][1] * down + world[0][2] * front) * 4,
        .y = (world[1][0] * right + world[1][1] * down + world[1][2] * front) * 4,
        .z = (world[2][0] * right + world[2][1] * down + world[2][2] * front) * 4,
        .yaw = yaw, .pitch = pitch, .roll = roll, .scale = CRAFT_SCALE };
    sr_draw_object(M_FIGHTER, &o);
}

/* 外からの視点が僚機にめり込むか */
static int mate_in_face(void)
{
    int r, total = 0;
    for (r = 0; r < 3; r++) {
        int d = ((world[r][0] * MATE_X + world[r][1] * MATE_Y + world[r][2] * MATE_Z) * 4 - eye[r]) >> 16;
        total += d * d;
    }
    return total < 26 * 26;
}

static void draw_soft(void) /* 影と雲。半透明 */
{
    int i, ground = height_at(pos_x >> 16, pos_z >> 16), high = (pos_y >> 16) - ground;

    if (view != COCKPIT && high < 260) { /* 影は太陽の反対側の地面に落ちる */
        long sx = SR_FIX(high) / sun[1] * sun[0], sz = SR_FIX(high) / sun[1] * sun[2];
        int under = height_at((pos_x + sx) >> 16, (pos_z + sz) >> 16);
        struct sr_object o = { .x = sx, .y = pos_y - SR_FIX(under + 7), .z = sz, .yaw = yaw,
                               .scale = CRAFT_SCALE, .alpha = 120 - high / 3 };
        sr_draw_object(M_SHADOW, &o);
    }
    for (i = 0; i < CLOUDS; i++) {
        struct sr_object o = { .x = away(cloud_x[i], pos_x), .y = pos_y - SR_FIX(cloud_y[i]),
                               .z = away(cloud_z[i], pos_z), .yaw = look_yaw, .scale = 256 + i * 16 };
        long near = sr_visible(M_CLOUD + i % 3, &o);
        if (near == SR_HIDDEN || near < 120) continue;
        o.alpha = near < 600 ? 10 + (near - 120) / 8 : 70;
        sr_draw_object(M_CLOUD + i % 3, &o);
    }
}

/* 急に曲がると翼端から雲を引く */
static void draw_trails(void)
{
    int side, i;

    if (view == COCKPIT) return;
    for (side = 0; side < 2; side++)
        for (i = 0; i < TRAIL - 1; i++) {
            int a = (trail_at + TRAIL - i) % TRAIL, b = (a + TRAIL - 1) % TRAIL;
            int alpha = trail_on[a] * (TRAIL - i) / TRAIL, wide;
            struct sr_dot *p = &dots[P_TRAIL + a * 2 + side], *q = &dots[P_TRAIL + b * 2 + side];
            short x[4], y[4];
            if (alpha < 6 || !trail_on[b] || !p->depth || !q->depth) continue;
            if (p->x < -900 || p->x > 1400 || q->x < -900 || q->x > 1400) continue;
            wide = (q->depth >> 12) + 1;
            x[0] = x[3] = p->x, x[1] = x[2] = q->x;
            y[0] = p->y - wide, y[1] = q->y - wide, y[2] = q->y + wide, y[3] = p->y + wide;
            sr_shape(x, y, SR_RGB(29, 30, 31), alpha, q->depth);
        }
}

/* ---- 光の点 ----------------------------------------------------------- */
static void set_point(int at, long x, long y, long z)
{
    points[at].x = x;
    points[at].y = y;
    points[at].z = z;
}

/* 機体の上の点(モデルの単位)を世界の向きに直す */
static void on_craft(int at, int x, int y, int z, int right, int down, int front)
{
    long p[3];
    int r;
    for (r = 0; r < 3; r++)
        p[r] = ((world[r][0] * x + world[r][1] * y + world[r][2] * z) >> 8) * CRAFT_SCALE * 4
             + (world[r][0] * right + world[r][1] * down + world[r][2] * front) * 4;
    set_point(at, p[0], p[1], p[2]);
}


static void move_points(void)
{
    int i, low = (pos_y >> 16) < 48 && heights[(pos_z >> 23) & 63][(pos_x >> 23) & 63] < -2;
    int turning = roll > 7200 || roll < -7200 || pitch > 3000;

    set_point(P_SUN, eye[0] + (long)sun[0] * 800, eye[1] + (long)sun[1] * 800, eye[2] + (long)sun[2] * 800);
    on_craft(P_JET, 26, 0, -252, 0, 0, 0);
    on_craft(P_JET + 1, -26, 0, -252, 0, 0, 0);
    on_craft(P_JET + 2, 26, 0, -252, MATE_X, MATE_Y, MATE_Z);
    on_craft(P_JET + 3, -26, 0, -252, MATE_X, MATE_Y, MATE_Z);

    trail_at = (trail_at + 1) % TRAIL;
    trail_on[trail_at] = turning ? 70 : 0;
    for (i = 0; i < 2; i++) {
        on_craft(P_TIPS + i, i ? 200 : -200, 0, -150, 0, 0, 0);
        trail[trail_at][i][0] = pos_x + points[P_TIPS + i].x;
        trail[trail_at][i][1] = pos_y - points[P_TIPS + i].y;
        trail[trail_at][i][2] = pos_z + points[P_TIPS + i].z;
    }
    for (i = 0; i < TRAIL * 2; i++) {
        long *t = trail[i / 2][i & 1];
        set_point(P_TRAIL + i, away(t[0], pos_x), pos_y - t[1], away(t[2], pos_z));
    }
    for (i = 0; i < SPRAY; i++) {
        if (spray_age[i]) spray_age[i]--;
        else if (low && (rnd() & 3) == 0) {
            spray_age[i] = 24;
            spray[i][0] = pos_x - world[0][2] * 4 * (rnd() & 15) + SR_FIX((int)(rnd() & 15) - 8);
            spray[i][2] = pos_z - world[2][2] * 4 * (rnd() & 15) + SR_FIX((int)(rnd() & 15) - 8);
            spray[i][1] = SR_FIX(2);
        }
        spray[i][1] += 12000;
        set_point(P_SPRAY + i, away(spray[i][0], pos_x), pos_y - spray[i][1], away(spray[i][2], pos_z));
    }
    for (i = 0; i < GLINTS; i++) { /* きらめきは 2048 単位ごとに繰り返す */
        long x = (long)((unsigned long)(glint_x[i] - pos_x + (sun[0] << 12)) << 5) >> 5;
        long z = (long)((unsigned long)(glint_z[i] - pos_z + (sun[2] << 12)) << 5) >> 5;
        x += eye[0], z += eye[2];
        set_point(P_GLINT + i, x, pos_y, z);
    }
    sr_project(points, dots, POINTS);
}

static int sun_is_hidden(void)
{
    int i;
    for (i = 1; i < 12; i++) { /* 太陽へ向かう線が山に当たるか */
        int far = i * 170;
        int h = height_at((int)(pos_x >> 16) + (sun[0] * far >> 14), (int)(pos_z >> 16) + (sun[2] * far >> 14));
        if (h > (pos_y >> 16) - (sun[1] * far >> 14)) return 1;
    }
    return 0;
}

static void draw_lights(void)
{
    struct sr_dot *s = &dots[P_SUN], *d;
    int i, craft_in_view = view != COCKPIT;
    long behind = MUL(world[0][2], cam[0][2]) + MUL(world[1][2], cam[1][2]) + MUL(world[2][2], cam[2][2]);

    /* 水面: 太陽の真下の帯だけが光る */
    for (i = 0, d = &dots[P_GLINT]; i < GLINTS; i++, d++) {
            int off = s->depth ? d->x - s->x : 999, shine, size;
            if (!d->depth || d->y < 0 || d->y > SCREEN) continue;
            if (off < 0) off = -off;
            if (off > 150 && d->depth < 260) continue; /* 遠い波頭は見えない */
            if (craft_in_view && d->x > 150 && d->x < 362 && d->y > 200 && d->y < 330) continue;
            if (height_at((pos_x + points[P_GLINT + i].x) >> 16, (pos_z + points[P_GLINT + i].z) >> 16) > 0) continue;
            shine = (sr_sin((i * 37 + tick * 9) * 700) >> 7) + 110; /* またたき */
            if (shine <= 0) continue;
            size = 4 + (d->depth >> 6);
            if (size > 22) size = 22;
            if (off < 150) light(I_SPARK, 8, d->x, d->y, size, shine * (150 - off) / 90);
            /* 波頭は横に長い筋 */
            sr_sprite_ex(I_SPARK, d->x, d->y, size * 90, size * 12 + 20, 0, shine / 3, 1);
        }
    for (i = 0, d = &dots[P_SPRAY]; i < SPRAY; i++, d++)
        if (spray_age[i] && d->depth)
            light(I_PUFF, 32, d->x, d->y, ((24 - spray_age[i]) * 3 + 20) * d->depth / 4096 + 6, spray_age[i] * 9);
    if (craft_in_view && behind > -3000)
        for (i = 0, d = &dots[P_JET]; i < (view == CHASE || !mate_in_face() ? 4 : 2); i++, d++) {
            int size = d->depth * 9 / 1900, k;
            if (!d->depth) continue;
            /* 尾へ向かって細く暗くなる。真後ろから見ると重なって明るい */
            long tx = -(MUL(world[0][2], cam[0][0]) + MUL(world[1][2], cam[1][0]) + MUL(world[2][2], cam[2][0]));
            long ty = -(MUL(world[0][2], cam[0][1]) + MUL(world[1][2], cam[1][1]) + MUL(world[2][2], cam[2][1]));
            for (k = 0; k < 5; k++)
                light(I_FLAME, 32, d->x + (tx * size * k >> 15), d->y + (ty * size * k >> 15),
                      size - size * k / 7, 190 - k * 38 + (rnd() & 31));
        }
    /* 太陽とレンズの光。山に隠れたら、ゆっくり消す */
    i = s->depth && !sun_is_hidden() && s->x > -60 && s->x < 572 && s->y > -60 && s->y < 572 ? 255 : 0;
    sun_light += (i - sun_light) / 6;
    if (sun_light > 8 && s->depth) {
        int cx = CENTER - s->x, cy = CENTER - s->y;
        light(I_GLOW, 128, s->x, s->y, 380, sun_light / 3);
        light(I_GLOW, 128, s->x, s->y, 90, sun_light * 3 / 4);
        light(I_FLARE, 64, s->x + cx * 3 / 4, s->y + cy * 3 / 4, 34, sun_light / 2);
        light(I_FLARE, 64, s->x + cx * 5 / 4, s->y + cy * 5 / 4, 60, sun_light / 2);
        light(I_FLARE, 64, s->x + cx * 7 / 4, s->y + cy * 7 / 4, 104, sun_light / 2);
    }
}

static void draw_hud(void)
{
    sr_text(92, 236, GREEN, hud[0]);
    sr_text(372, 236, GREEN, hud[1]);
    sr_text(238, 24, GREEN, hud[2]);
    sr_text(8, 488, GREEN, hud[3]);
    if (view == COCKPIT) { /* 水平線と平行な線。10 度ごと */
        int i;
        sr_sprite(I_MARK, CENTER, CENTER);
        for (i = -3; i <= 3; i++) {
            int lift = (i * 1820 - pitch) * 2400 / 65536;
            if (lift <= 190 && lift >= -190)
                sr_sprite_ex(I_LADDER, CENTER - (sr_sin(roll) * lift >> 14), CENTER - (sr_cos(roll) * lift >> 14),
                             256, 256, -roll, 255, 0);
        }
    }
}

/* ---- 全体 ------------------------------------------------------------ */
static void setup(void)
{
    int i;

    sr_lens(FOCAL, NEAR_Z);
    sr_fog(HAZE, 500, FAR_Z);
    sr_background(HAZE);
    sr_sun(SUN_YAW, SUN_HEIGHT, 105);
    make_sky();
    make_world();
    make_models();
    make_pictures();
    for (i = 0; i < GLINTS; i++) {
        glint_x[i] = (long)rnd() << 11;
        glint_z[i] = (long)rnd() << 11;
    }
    for (i = 0; i < CLOUDS; i++) {
        cloud_x[i] = (long)rnd() << 13;
        cloud_z[i] = (long)rnd() << 13;
        cloud_y[i] = 620 + (rnd() & 255);
    }
    { /* 空母へ向かう道のうち、陸がいちばん低い向きから始める */
        int turn, far, best = 0x7FFFFFFF;
        for (turn = 0; turn < 65536; turn += 2048) {
            int high = 0;
            for (far = 0; far <= 2200; far += 100) {
                int h = height_at(ship_x * CELL - (sr_sin(turn) * far >> 14),
                                  ship_z * CELL - (sr_cos(turn) * far >> 14));
                if (h > high) high = h;
            }
            if (high < best) best = high, yaw = cam_yaw = turn;
        }
    }
    pos_x = SR_FIX(ship_x * CELL - (sr_sin(yaw) * 2000 >> 14)) & WORLD_MASK;
    pos_z = SR_FIX(ship_z * CELL - (sr_cos(yaw) * 2000 >> 14)) & WORLD_MASK;
    pos_y = SR_FIX(60);
}

int main(void)
{
    int space, before = 1, result;

    /* 68020 の命令で作ってあるので、先に CPU の種類を見る */
    result = _iocs_b_bpeek((void *)0xCBC) < 2 ? SR_NO_ENGINE : sr_open(SCREEN);
    if (result != SR_OK) {
        printf(result == SR_NO_ENGINE ? "68030, Sylvia and Olivia are needed (xnr: --cpu 68030 --ext sylvia,olivia)\n"
                                      : "cannot start\n");
        return 1;
    }
    _iocs_b_putmes(3, 24, 15, 20, "MAKING THE WORLD");
    setup();

    while (!(_iocs_bitsns(0) & 0x02)) {
        space = _iocs_bitsns(6) & 0x20;
        if (_iocs_bitsns(3) & 0x40) automatic = 1;
        if (space && !before) view = (view + 1) % VIEWS, view_locked = 1;
        if (!view_locked) { /* 触らなければ視点も自動で変わる */
            int at = tick % 2400;
            view = at < 1100 ? CHASE : at < 1600 ? OUTSIDE : at < 2000 ? COCKPIT : CHASE;
        }
        before = space;
        fly(_iocs_bitsns(7));

        sr_begin();
        look();
        move_points();
        draw_sky();
        if (view != COCKPIT) {
            draw_craft(0, 0, 0);
            if (view == CHASE || !mate_in_face()) draw_craft(MATE_X, MATE_Y, MATE_Z);
        } else
            draw_craft(MATE_X, MATE_Y, MATE_Z + 60);
        draw_land();
        draw_soft();
        draw_trails();
        if ((tick & 7) == 0) {
            sprintf(hud[0], "%4d KT", 480 - (int)(sr_sin(pitch) * 60 >> 14));
            sprintf(hud[1], "%5ld FT", (pos_y >> 16) * 11 / 5);
            sprintf(hud[2], "%03d", (int)((long)yaw * 360 >> 16));
            sprintf(hud[3], "%2d.%d FPS %4d POLY", sr_stats.fps10 / 10, sr_stats.fps10 % 10, sr_stats.polygons);
        }
        draw_lights();
        draw_hud();
        sr_end();
        tick++;
    }
    sr_close();
    return 0;
}
