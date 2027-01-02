/*
 * 夕暮れの市街地を激走する車のデモ(serenity ライブラリを使用)
 * X68030 と Serenity 拡張が必要(xnr: --cpu 68030 --ext sylvia,olivia)
 *
 *   はじめは自動で走る。矢印キーを押すと手動になる
 *   上: アクセル   下: ブレーキ・後退   左右: ハンドル   Z: サイドブレーキ(滑らせる)
 *   A: 自動に戻す   SPACE: 視点(追いかける、運転席、道端、まわりから)   ESC: 終了
 *
 * Olivia: 空、街、道路、車、街灯が照らす路面、影、タイヤの跡
 * Sylvia: 街灯、看板、信号、前照灯、尾灯、ぬれた路面への映りこみ、煙、火花、計器
 *
 * 座標は 16.16 で、自分の車を原点にして渡す。長さの 8 単位が 1m。
 */
#include <stdio.h>
#include <x68k/iocs.h>
#include "city.h"

#define SCREEN 512
#define CENTER 256
#define FOCAL 382
#define FOCAL_FAR 640 /* 道端からは望遠で */
#define NEAR_Z 12
#define FAR_Z 3200
#define HAZE SR_RGB(13, 8, 12)
#define WORLD_MASK 0x1FFFFFFFL
#define CAR_SCALE 32
#define CARS 22
#define LIGHTS 150 /* 1コマに集める光。映りこみは別 */
#define PUFFS 24
#define SPARKS 20
#define SKIDS 16
#define CORNER 4700 /* 交差点を曲がる速さ。1コマに進む距離の 1024 倍 */
#define TOP 9800

enum { CHASE, DRIVER, ROADSIDE, AROUND, VIEWS };

struct car { /* まっすぐ走り、信号で止まる */
    short dir, line, lane; /* 進む向き、道路の中心、道路の中心から右への距離 */
    long at;               /* 道に沿った位置、16.16 */
    short speed, wish, gap;
    short paint, shake;
    short x, z;            /* 街での位置 */
};
struct light { unsigned char image, wet; short size, alpha; };
struct bit { long x, y, z, dx, dy, dz; short age; };

static const signed char dir_x[4] = { 0, 1, 0, -1 }, dir_z[4] = { 1, 0, -1, 0 };

static struct car cars[CARS];
static struct bit puffs[PUFFS], sparks[SPARKS];
static struct { long x[2], z[2]; short on; } skids[SKIDS][2];
static int skid_at, puff_at, spark_at, skid_left; /* 跡が消えるまでのコマ数 */

static long pos_x, pos_z;              /* 自分の位置 */
static long vel_x, vel_z;              /* 1コマに進む距離の 1024 倍 */
static int yaw, ahead, sliding, steer, body_roll, body_pitch, wheel_turn, braking, jolt;
static int automatic = 1, road_dir, road_line, lane = -24, plan, planned = -1;
static int view, view_locked, focal;
static unsigned long tick;

static long eye[3];                    /* 自分の車から見た視点 */
static int cam_yaw, cam_pitch, cam_roll, look_yaw;
static long post_x, post_z;            /* 道端のカメラ */
static int post_on;

static struct sr_point points[LIGHTS * 2];
static struct sr_dot dots[LIGHTS * 2];
static struct light lights[LIGHTS];
static int light_count;

/* 街がつながっているので、近いほうの差を使う */
static long away(long a, long b) { return (long)((unsigned long)(a - b) << 3) >> 3; }
static int between(int a, int b) { return ((a - b + WORLD / 2) & (WORLD - 1)) - WORLD / 2; }
static int limit(int n, int most) { return n > most ? most : n < -most ? -most : n; }
static int absolute(int n) { return n < 0 ? -n : n; }
#define MUL(a, b) ((long)(a) * (b) >> 14)

/* ---- 絵 -------------------------------------------------------------- */
static void make_pictures(void)
{
    static unsigned short dot[128 * 128];
    static const unsigned short color[7] = {
        SR_RGB(28, 28, 26), SR_RGB(31, 19, 6), SR_RGB(31, 4, 3), SR_RGB(5, 31, 14),
        SR_RGB(5, 25, 31), SR_RGB(31, 7, 18), SR_RGB(31, 21, 4) };
    int i, x, y;

    for (i = 0; i < 7; i++) sr_image_glow(L_WHITE + i, 32, color[i]);
    sr_image_glow(I_SPARK, 8, SR_RGB(31, 24, 12));
    for (y = 0; y < 32; y++)
        for (x = 0; x < 32; x++) {
            int dx = x * 2 - 31, dy = y * 2 - 31, l = 1000 - dx * dx - dy * dy;
            l = l < 0 ? 0 : l * 11 / 1000;
            dot[y * 32 + x] = SR_RGB(l, l, l + l / 8);
        }
    sr_image(I_PUFF, 32, 32, dot);

    /* 回転計。左下から右下へ 270 度 */
    for (y = 0; y < 128; y++)
        for (x = 0; x < 128; x++) {
            long dx = x * 2 - 127, dy = y * 2 - 127, far = dx * dx + dy * dy;
            int turn = (sr_angle(dx, -dy) + 24576) & 0xFFFF, step = turn % 6144, c = 0; /* 8 目盛り */
            if (far < 126L * 126) c = SR_RGB(1, 1, 2);
            if (turn <= 49152 + 300) {
                if (far < 122L * 122 && far > 116L * 116) c = turn > 39000 ? SR_RGB(31, 4, 3) : SR_RGB(20, 24, 26);
                if (far < 116L * 116 && far > 98L * 98 && (step < 500 || step > 5644)) c = SR_RGB(28, 30, 30);
                if (far < 116L * 116 && far > 106L * 106 && step > 2800 && step < 3300) c = SR_RGB(16, 18, 20);
            }
            dot[y * 128 + x] = c;
        }
    sr_image(I_METER, 128, 128, dot);
    for (i = 0; i < 6 * 108; i++) dot[i] = i < 6 * 48 || i >= 6 * 108 ? SR_RGB(31, 9, 4) : 0;
    sr_image(I_NEEDLE, 6, 108, dot);
}

static unsigned short sky[32];

static void make_sky(void)
{
    static const unsigned char keys[5][3] = {
        { 27, 14, 12 }, { 21, 11, 15 }, { 12, 8, 16 }, { 6, 5, 13 }, { 2, 3, 8 } };
    int i;
    for (i = 0; i < 32; i++) {
        int scaled = i * 128 / 31, k = scaled >> 5 > 3 ? 3 : scaled >> 5, t = scaled - k * 32;
        const unsigned char *u = keys[k];
        sky[i] = (u[0] * 32 + (u[3] - u[0]) * t) >> 5 << 11 | (u[1] * 64 + (u[4] - u[1]) * 2 * t) >> 5 << 5
               | (u[2] * 32 + (u[5] - u[2]) * t) >> 5;
    }
}

/* ---- 見通し ----------------------------------------------------------- */
/* 街の (x,z) から (dx,dz) 先まで、建物にさえぎられずに見えるか。
   Sylvia の光には奥行きがないので、これで建物の後ろの光を消す */
static int clear_view(int x, int z, int dx, int dz)
{
    enum { HALF = WALL - 4 };
    int x0 = dx < 0 ? x + dx : x, x1 = dx < 0 ? x : x + dx, z0 = dz < 0 ? z + dz : z, z1 = dz < 0 ? z : z + dz;
    int tx, tz, reach = HALF * (absolute(dx) + absolute(dz));

    for (tz = (z0 + 140) >> 10; tz <= (z1 - 140) >> 10; tz++)
        for (tx = (x0 + 140) >> 10; tx <= (x1 - 140) >> 10; tx++) {
            int cx = tx * TILE + TILE / 2, cz = tz * TILE + TILE / 2, cross;
            if (x1 <= cx - HALF || x0 >= cx + HALF || z1 <= cz - HALF || z0 >= cz + HALF) continue;
            cross = dx * (cz - z) - dz * (cx - x);
            if (cross < reach && cross > -reach) return 0;
        }
    return 1;
}

/* ---- 信号 ------------------------------------------------------------- */
/* 0: 青 1: 黄 2: 赤。way は 0 が南北、1 が東西。自分の走る道は青を長くして、流れを止めない */
static int signal_color(int way)
{
    int at = tick % 840;
    if (way == (road_dir & 1)) return at < 620 ? 0 : at < 670 ? 1 : 2;
    return at < 690 ? 2 : at < 790 ? 0 : at < 825 ? 1 : 2;
}

/* ---- ほかの車 ----------------------------------------------------------- */
static void place(struct car *c)
{
    int along = c->at >> 16;
    int side = c->dir == 0 || c->dir == 3 ? c->line + c->lane : c->line - c->lane;
    c->x = (c->dir & 1 ? along : side) & (WORLD - 1);
    c->z = (c->dir & 1 ? side : along) & (WORLD - 1);
}

/* 遠くへ離れた車を、行く手のどこかに置き直す */
static void renew(struct car *c, int first)
{
    int px = pos_x >> 16, pz = pos_z >> 16, tries, i;

    for (tries = 0; tries < 6; tries++) {
        int sign = dir_x[road_dir] + dir_z[road_dir];
        int here = road_dir & 1 ? px : pz, far = first ? 250 + sr_random(2400) : 1900 + sr_random(900);
        if (sr_random(100) < 64) { /* 同じ道 */
            c->dir = sr_random(5) < 3 ? road_dir : road_dir ^ 2;
            c->line = road_line;
            c->at = (long)((here + sign * far) & (WORLD - 1)) << 16;
        } else { /* 先で交わる道。建物の陰になる所 */
            int cross = ((here + sign * (sr_random(3) * TILE + TILE)) >> 10 << 10) & (WORLD - 1);
            int off = 300 + sr_random(900);
            c->dir = (road_dir + 1 + sr_random(2) * 2) & 3;
            c->line = cross;
            c->at = (long)((road_line + (sr_random(2) ? off : -off)) & (WORLD - 1)) << 16;
        }
        c->lane = sr_random(2) ? -72 : -24;
        c->wish = 2300 + sr_random(1500);
        c->speed = c->wish;
        c->paint = sr_random(PAINTS);
        c->gap = 999;
        c->shake = 0;
        place(c);
        for (i = 0; i < CARS; i++)
            if (&cars[i] != c && absolute(between(cars[i].x, c->x)) < 90 && absolute(between(cars[i].z, c->z)) < 90) break;
        if (i == CARS) return;
    }
}

/* (dir, line, lane) の車線で、街の (x,z) より前にある最も近い物までの距離 */
static int gap_ahead(int dir, int x, int z, int wide, const struct car *self, int *speed)
{
    int i, best = 999;

    for (i = 0; i < CARS; i++) {
        const struct car *o = &cars[i];
        int dx, dz, front, side;
        if (o == self) continue;
        dx = between(o->x, x), dz = between(o->z, z);
        front = dx * dir_x[dir] + dz * dir_z[dir];
        side = dx * dir_z[dir] - dz * dir_x[dir];
        if (front > 0 && front < best && side < wide && side > -wide) {
            best = front;
            if (speed) *speed = o->dir == dir ? o->speed : o->dir == (dir ^ 2) ? -o->speed : 0;
        }
    }
    return best;
}

static void move_cars(void)
{
    int i, px = pos_x >> 16, pz = pos_z >> 16;

    for (i = 0; i < CARS; i++) {
        struct car *c = &cars[i];
        int sign = dir_x[c->dir] + dir_z[c->dir], along = c->at >> 16, goal = c->wish, stop, gap;
        int dx = between(c->x, px), dz = between(c->z, pz), front, side;
        int cx, cz, to_x, to_z;

        if (absolute(dx) > 2900 || absolute(dz) > 2900
            || (dx * dir_x[road_dir] + dz * dir_z[road_dir] < -700 && (tick + i) % 32 == 0)) {
            renew(c, 0);
            continue;
        }
        if ((tick + i) % 6 == 0) c->gap = gap_ahead(c->dir, c->x, c->z, 20, c, 0);
        gap = c->gap;
        /* 自分の車も、前にいれば避けて止まる */
        front = -(dx * dir_x[c->dir] + dz * dir_z[c->dir]);
        side = -(dx * dir_z[c->dir] - dz * dir_x[c->dir]);
        if (front > 0 && front < gap && side < 24 && side > -24) gap = front;
        if (gap < 300) goal = gap < 62 ? 0 : limit((gap - 55) * 14, goal);

        /* 次の停止線まで。赤か、自分の車が突っこんでくる交差点の手前で止まる */
        stop = sign > 0 ? TILE - (along & (TILE - 1)) : along & (TILE - 1);
        if (stop == 0) stop = TILE;
        cx = c->dir & 1 ? along + sign * stop : c->line, cz = c->dir & 1 ? c->line : along + sign * stop;
        stop -= 172;
        if (stop > -14 && stop < 260) {
            int go = signal_color(c->dir & 1) == 0 || (signal_color(c->dir & 1) == 1 && stop < 70);
            to_x = between(cx, px), to_z = between(cz, pz);
            if ((c->dir & 1) != (road_dir & 1) && ahead > 2000 && absolute(to_x) + absolute(to_z) < 1100
                && to_x * dir_x[road_dir] + to_z * dir_z[road_dir] > -60)
                go = 0;
            if (!go) goal = stop < 6 ? 0 : limit(stop * 16 + 200, goal);
        }
        c->speed += limit(goal - c->speed, goal < c->speed ? 120 : 24);
        if (c->speed < 0) c->speed = 0;
        c->at = (c->at + sign * ((long)c->speed << 6)) & WORLD_MASK;
        if (c->shake) c->shake -= c->shake > 0 ? 1 : -1;
        place(c);
    }
}

/* ---- 煙と火花 ---------------------------------------------------------- */
static void emit(struct bit *b, long x, long y, long z, long dx, long dy, long dz, int age)
{
    b->x = x, b->y = y, b->z = z, b->dx = dx, b->dy = dy, b->dz = dz, b->age = age;
}

static void burst(long x, long z, int count)
{
    while (count--) {
        emit(&sparks[spark_at], x, SR_FIX(5 + sr_random(6)), z, vel_x * 40 + ((long)sr_random(1000) - 500) * 260,
             sr_random(1000) * 180L, vel_z * 40 + ((long)sr_random(1000) - 500) * 260, 16 + sr_random(14));
        spark_at = (spark_at + 1) % SPARKS;
    }
}

static void move_bits(void)
{
    int i;
    for (i = 0; i < PUFFS; i++) {
        struct bit *b = &puffs[i];
        if (b->age) b->age--, b->x += b->dx, b->y += b->dy, b->z += b->dz;
    }
    for (i = 0; i < SPARKS; i++) {
        struct bit *b = &sparks[i];
        if (!b->age) continue;
        b->age--, b->x += b->dx, b->y += b->dy, b->z += b->dz, b->dy -= 9000;
        if (b->y < 0) b->y = 0, b->dy = -b->dy / 2;
    }
}

/* ---- 自動運転 ----------------------------------------------------------- */
static void autopilot(int *gas, int *brake)
{
    int px = pos_x >> 16, pz = pos_z >> 16, fx = dir_x[road_dir], fz = dir_z[road_dir];
    int along = road_dir & 1 ? px : pz, sign = fx + fz;
    int off = fx ? between(road_line, pz) * fx : between(px, road_line) * fz; /* 道路の中心から右へ */
    int next = sign > 0 ? TILE - (along & (TILE - 1)) : along & (TILE - 1);
    int crossing = ((along + sign * next) >> 10) & (TILES - 1), goal = TOP, want = lane, error, gap, speed = 0, k;

    if (crossing != planned && next < 900) { /* 次の交差点でどうするか */
        int n = sr_random(100);
        planned = crossing;
        plan = tick < 300 || n < 48 ? 0 : n < 74 ? 1 : -1;
    }
    if (plan && crossing == planned) {
        goal = CORNER + (next > 130 ? (next - 130) * 10 : 0);
        if (next + plan * 24 < 118) { /* 曲がりはじめる */
            int passed = road_line >> 10;
            road_dir = (road_dir + plan) & 3;
            road_line = crossing * TILE;
            lane = -24;
            plan = 0;
            planned = passed; /* いま曲がっている交差点では、もう曲がらない */
            *brake = ahead > CORNER + 600;
            return;
        }
    }
    /* 空いている車線を選ぶ。対向車線は最後の手段 */
    if (tick % 12 == 0 && !(plan && next < 420)) {
        static const signed char choice[3] = { -24, -72, 24 };
        int best = -9999;
        for (k = 0; k < 3; k++) {
            int to = choice[k] - off, score, room, other = 0;
            room = gap_ahead(road_dir, px + fz * to, pz - fx * to, 23, 0, &other);
            if (other < 0) room /= 2;
            score = (room > 800 ? 800 : room) - absolute(choice[k] - lane) - (k == 2 ? 230 : 0);
            if (score > best) best = score, want = choice[k];
        }
        lane = want;
    }
    gap = gap_ahead(road_dir, px, pz, 21, 0, &speed);
    if (gap < 420) {
        int safe = (speed > 0 ? speed : 0) + (gap - 50) * 17;
        if (safe < goal) goal = safe;
    }
    error = lane - off;
    /* 道から大きく外れたら、ほぼ真横へ向けて戻る */
    want = road_dir * 16384 + limit(error * 110 - (int)(sliding * 2 / 3), absolute(error) > 130 ? 13000 : 5200);
    k = (short)(want - yaw);
    steer += limit(limit(k / 6, 256) - steer, 60);
    *gas = ahead < goal;
    *brake = ahead > goal + 500;
}

/* ---- 走る ------------------------------------------------------------- */
static void drive(void)
{
    int arrows = _iocs_bitsns(7), slide_key = _iocs_bitsns(5) & 0x04, gas = 0, brake = 0, rate, i, grip, before = ahead;
    int px, pz, tx, tz;
    long fx, fz;

    if (arrows & 0x78) automatic = 0;
    if (automatic) {
        slide_key = 0;
        autopilot(&gas, &brake);
    } else {
        int want = arrows & 0x08 ? -256 : arrows & 0x20 ? 256 : 0;
        gas = arrows & 0x10, brake = arrows & 0x40;
        steer += limit(want - steer, want ? 26 : 44);
    }
    /* 速さに応じて曲がれる量 */
    rate = ahead < CORNER ? ahead * 540 / CORNER : 540 - (ahead - CORNER) * 210 / CORNER;
    if (slide_key) rate = rate * 3 / 2;
    yaw = (yaw + steer * rate / 256) & 0xFFFF;
    fx = sr_sin(yaw), fz = sr_cos(yaw);
    ahead = MUL(vel_x, fx) + MUL(vel_z, fz);
    sliding = MUL(vel_x, fz) - MUL(vel_z, fx);
    if (gas && ahead < TOP) ahead += 4 + (TOP - ahead) / 190;
    if (brake) ahead -= ahead > 0 ? 90 : ahead > -1800 ? 20 : 0;
    ahead -= ahead / 700;
    if (slide_key) ahead -= ahead / 90;
    grip = slide_key ? 245 : 226;
    sliding = sliding * grip / 256;
    braking = brake || slide_key;
    vel_x = MUL(fx, ahead) + MUL(fz, sliding);
    vel_z = MUL(fz, ahead) - MUL(fx, sliding);
    pos_x = (pos_x + (vel_x << 6)) & WORLD_MASK;
    pos_z = (pos_z + (vel_z << 6)) & WORLD_MASK;
    px = pos_x >> 16, pz = pos_z >> 16;

    /* 建物。区画の中心から見て、浅いほうへ押し戻す */
    tx = (px & (TILE - 1)) - TILE / 2, tz = (pz & (TILE - 1)) - TILE / 2;
    if (absolute(tx) < WALL + 12 && absolute(tz) < WALL + 12) {
        int hit = ahead;
        if (absolute(tx) > absolute(tz)) {
            pos_x = (pos_x + SR_FIX(tx > 0 ? WALL + 12 - tx : -WALL - 12 - tx)) & WORLD_MASK;
            vel_x = -vel_x / 3, vel_z = vel_z * 15 / 16;
            burst(SR_FIX(tx > 0 ? -11 : 11), 0, absolute(hit) > 900 ? 4 : 0);
        } else {
            pos_z = (pos_z + SR_FIX(tz > 0 ? WALL + 12 - tz : -WALL - 12 - tz)) & WORLD_MASK;
            vel_z = -vel_z / 3, vel_x = vel_x * 15 / 16;
            burst(0, SR_FIX(tz > 0 ? -11 : 11), absolute(hit) > 900 ? 4 : 0);
        }
        if (absolute(hit) > 2500) jolt = 10;
    }
    for (i = 0; i < CARS; i++) { /* ほかの車 */
        struct car *c = &cars[i];
        int dx = between(c->x, px), dz = between(c->z, pz), front, side, long_ = c->paint == 5 ? 50 : 42;
        if (absolute(dx) > 60 || absolute(dz) > 60) continue;
        front = dx * dir_x[c->dir] + dz * dir_z[c->dir];
        side = dx * dir_z[c->dir] - dz * dir_x[c->dir];
        if (absolute(front) > long_ || absolute(side) > 19) continue;
        if (absolute(side) > 12) { /* 横から: はじき合う */
            int push = side > 0 ? -2 : 2;
            pos_x = (pos_x + SR_FIX(push * dir_z[c->dir])) & WORLD_MASK;
            pos_z = (pos_z - SR_FIX(push * dir_x[c->dir])) & WORLD_MASK;
            vel_x = vel_x * 31 / 32, vel_z = vel_z * 31 / 32;
        } else { /* 前後から: 速さを分け合う */
            int mine = (vel_x * dir_x[c->dir] + vel_z * dir_z[c->dir]);
            if ((front > 0) == (mine > c->speed)) {
                int shared = (mine + c->speed) / 2;
                vel_x = dir_x[c->dir] ? shared * dir_x[c->dir] : vel_x / 2;
                vel_z = dir_z[c->dir] ? shared * dir_z[c->dir] : vel_z / 2;
                c->speed = shared > 0 ? shared * 5 / 4 : 0;
                jolt = 12;
            }
        }
        c->shake = side > 0 ? 24 : -24;
        burst(SR_FIX(dx / 2), SR_FIX(dz / 2), 3);
    }

    /* 車体の傾きと、タイヤ */
    body_roll += (limit(-steer * ahead / 1900, 1100) - body_roll) / 8;
    body_pitch += (limit((ahead - before) * 9, 500) - body_pitch) / 8;
    wheel_turn -= ahead * 23 / 8;
    if (jolt) jolt--;
    skid_at = (skid_at + 1) % SKIDS;
    {
        int slip = absolute(sliding) > 1000 || (brake && ahead > 3500);
        if (slip) skid_left = SKIDS;
        else if (skid_left) skid_left--;
        for (i = 0; i < 2; i++) {
            long wx = (fz * (i ? 9 : -9) - fx * 13) * 4, wz = (-fx * (i ? 9 : -9) - fz * 13) * 4;
            skids[skid_at][i].x[0] = pos_x + wx - fz * 6, skids[skid_at][i].z[0] = pos_z + wz + fx * 6;
            skids[skid_at][i].x[1] = pos_x + wx + fz * 6, skids[skid_at][i].z[1] = pos_z + wz - fx * 6;
            skids[skid_at][i].on = slip;
            if (slip && (tick & 1) == i) {
                emit(&puffs[puff_at], wx, SR_FIX(3), wz, vel_x * 12, 14000, vel_z * 12, 30);
                puff_at = (puff_at + 1) % PUFFS;
            }
        }
    }
    move_bits();
    /* 煙と火花の位置は自分の車から測るので、車が進んだ分を戻す */
    for (i = 0; i < PUFFS; i++) puffs[i].x -= vel_x << 6, puffs[i].z -= vel_z << 6;
    for (i = 0; i < SPARKS; i++) sparks[i].x -= vel_x << 6, sparks[i].z -= vel_z << 6;

    if (!automatic) { /* 自動に戻したときのために、いまの道を覚える */
        int dir = ((yaw + 8192) >> 14) & 3, cross = dir & 1 ? pz : px;
        int line = ((cross + TILE / 2) >> 10 << 10) & (WORLD - 1);
        if (absolute(between(cross, line)) < 130) road_dir = dir, road_line = line;
        planned = -1, plan = 0;
    }
}

/* ---- 視点 ------------------------------------------------------------- */
static void look(void)
{
    long fx, fz, sx, sz;
    int back, up, px = pos_x >> 16, pz = pos_z >> 16, lens = view == ROADSIDE ? FOCAL_FAR : FOCAL;

    if (focal != lens) sr_lens(focal = lens, NEAR_Z);

    cam_roll = body_roll / 3;
    if (view == CHASE) {
        /* 進む向きと車の向きの間を、遅れて追う */
        int slip = ahead > 1500 ? limit(sliding * 10000 / ahead, 9000) : 0;
        cam_yaw += (short)(yaw + slip / 2 - cam_yaw) / 9;
        look_yaw = cam_yaw;
        back = 58 + ahead / 700, up = 21;
        cam_pitch = -1350;
    } else if (view == DRIVER) {
        look_yaw = yaw;
        back = 1, up = 15; /* 屋根の上。ボンネットが見える */
        cam_pitch = body_pitch - 700, cam_roll = -body_roll / 2;
    } else if (view == AROUND) {
        look_yaw = yaw + 26000 + (int)(tick % 2000) * 46;
        back = 62, up = 12;
        cam_pitch = -500;
    } else {
        int dx, dz, far, turn, tilt;
        if (post_on) {
            dx = between(post_x, px), dz = between(post_z, pz);
            far = absolute(dx) + absolute(dz);
            if (far > 480 || !clear_view(px, pz, dx, dz)
                || (far > 200 && dx * (int)vel_x + dz * (int)vel_z < 0)) post_on = 0;
        }
        if (!post_on) { /* 行く手の道端に置き直す。曲がる前なら交差点の角 */
            int along = plan ? 250 : 330, side = tick & 1 ? 118 : -118;
            int off = road_dir & 1 ? between(road_line, pz) * dir_x[road_dir] : between(px, road_line) * dir_z[road_dir];
            post_x = (px + dir_x[road_dir] * along + dir_z[road_dir] * (side - off)) & (WORLD - 1);
            post_z = (pz + dir_z[road_dir] * along - dir_x[road_dir] * (side - off)) & (WORLD - 1);
            post_on = 2;
        }
        eye[0] = away(SR_FIX(post_x), pos_x), eye[1] = SR_FIX(-16), eye[2] = away(SR_FIX(post_z), pos_z);
        sx = eye[0] >> 12, sz = eye[2] >> 12;
        turn = sr_angle(-sx, -sz);
        far = (absolute(sx) > absolute(sz) ? absolute(sx) + absolute(sz) / 2 : absolute(sz) + absolute(sx) / 2);
        tilt = -(short)sr_angle(9 * 16, far);
        if (post_on == 2) look_yaw = turn, cam_pitch = tilt, post_on = 1;
        look_yaw += (short)(turn - look_yaw) / 2;
        cam_pitch += (tilt - cam_pitch) / 2;
        cam_roll = 0;
        sr_camera(eye[0], eye[1], eye[2], look_yaw, cam_pitch, 0);
        return;
    }
    if (jolt) cam_pitch += (jolt & 1 ? 40 : -40) * jolt / 3, cam_roll += (jolt & 2 ? 30 : -30) * jolt / 2;
    if (ahead > 7000) cam_pitch += sr_random((ahead - 7000) / 90 + 1) - (ahead - 7000) / 180; /* 速いと揺れる */
    fx = sr_sin(look_yaw), fz = sr_cos(look_yaw);
    eye[0] = -fx * back * 4, eye[1] = SR_FIX(-up), eye[2] = -fz * back * 4;
    { /* 建物の中に入ったら、浅いほうへ押し出す */
        enum { OUT = WALL + 14 };
        int tx = (((pos_x + eye[0]) >> 16) & (TILE - 1)) - TILE / 2, tz = (((pos_z + eye[2]) >> 16) & (TILE - 1)) - TILE / 2;
        if (absolute(tx) < OUT && absolute(tz) < OUT) {
            if (absolute(tx) > absolute(tz)) eye[0] += SR_FIX(tx > 0 ? OUT - tx : -OUT - tx);
            else eye[2] += SR_FIX(tz > 0 ? OUT - tz : -OUT - tz);
        }
    }
    sr_camera(eye[0], eye[1], eye[2], look_yaw, cam_pitch, cam_roll);
}

/* ---- 描く ------------------------------------------------------------- */
static void draw_city(void)
{
    static short order[64], depths[64];
    static struct sr_object tiles[64];
    static unsigned char block[64];
    int px = pos_x >> 16, pz = pos_z >> 16, n = 0, i, j, k, near = 0;
    static int trim; /* 多角形が上限の 2048 に近づいたら、細かい模型を使う距離を縮める */

    if (sr_stats.polygons > 1750) trim += trim < 560 ? 40 : 0;
    else if (sr_stats.polygons < 1500 && trim) trim -= 4;

    for (j = -3; j <= 3; j++)
        for (i = -3; i <= 3; i++) {
            int tx = (px >> 10) + i, tz = (pz >> 10) + j, slot = (j + 3) * 7 + i + 3, mix;
            struct sr_object *o = &tiles[slot];
            long depth;
            o->x = ((long)(tx * TILE + TILE / 2) << 16) - pos_x;
            o->z = ((long)(tz * TILE + TILE / 2) << 16) - pos_z;
            o->yaw = 0;
            o->flags = 0;
            depth = sr_visible(M_BLOCK, o);
            if (depth == SR_HIDDEN) continue;
            mix = hash(tx & (TILES - 1), tz & (TILES - 1), 5);
            block[slot] = mix % BLOCKS;
            for (k = n++; k > 0 && depths[k - 1] > depth; k--) depths[k] = depths[k - 1], order[k] = order[k - 1];
            depths[k] = depth, order[k] = slot;
        }
    for (k = 0; k < n; k++) {
        struct sr_object *o = &tiles[order[k]];
        int depth = depths[k], variant = block[order[k]];
        o->flags = SR_ALWAYS;
        sr_draw_object(depth < 760 - trim / 2 ? M_GROUND : M_GROUND_FAR, o);
        if (near < 3 && depth < 1100) {
            struct sr_object pool = *o;
            pool.flags = SR_ADD | SR_ALWAYS;
            sr_draw_object(M_POOLS, &pool);
            near++;
        }
        o->yaw = variant * 7 % 4 * 16384;
        sr_draw_object(depth < 980 - trim ? M_BLOCK + variant : M_BLOCK_FAR + variant, o);
    }
    for (j = 0; j < 2; j++) /* 近くの交差点の信号機 */
        for (i = 0; i < 2; i++)
            sr_draw(M_SIGNAL, ((long)((px >> 10) + i) << 26) - pos_x, 0, ((long)((pz >> 10) + j) << 26) - pos_z, 0);
}

static void draw_cars(void)
{
    struct sr_object o = { .yaw = yaw, .pitch = body_pitch, .roll = body_roll, .scale = CAR_SCALE };
    struct sr_object shadow = { .yaw = yaw, .alpha = 150 };
    long fx = sr_sin(yaw), fz = sr_cos(yaw);
    int i;

    sr_draw_object(M_PLAYER, &o);
    if (view != DRIVER) {
        sr_draw_object(M_SHADOW, &shadow);
        for (i = 0; i < 4; i++) { /* 車輪。前の2つはハンドルで向きが変わる */
            int right = i & 1 ? 8 : -8, front = i & 2 ? 13 : -13;
            struct sr_object w = {
                .x = (fz * right + fx * front) * 4, .y = -29 * 8192, .z = (-fx * right + fz * front) * 4,
                .yaw = yaw + 16384 + (i & 2 ? steer * 18 : 0), .roll = wheel_turn, .scale = CAR_SCALE };
            sr_draw_object(M_WHEEL, &w);
        }
    }
    {
        struct sr_object beam = { .yaw = yaw, .flags = SR_ADD };
        sr_draw_object(M_BEAM, &beam);
    }
    for (i = 0; i < CARS; i++) {
        struct car *c = &cars[i];
        struct sr_object t = { .x = away(SR_FIX(c->x), pos_x), .z = away(SR_FIX(c->z), pos_z), .scale = CAR_SCALE };
        long depth;
        /* 1コマの中での細かい位置は at に残っている */
        if (c->dir & 1) t.x = away(c->at, pos_x);
        else t.z = away(c->at, pos_z);
        t.yaw = c->dir * 16384 + c->shake * (c->shake & 2 ? 20 : -20);
        depth = sr_visible(M_TRAFFIC + c->paint, &t);
        if (depth == SR_HIDDEN || depth > 2600) continue;
        t.flags = SR_ALWAYS;
        sr_draw_object((depth < 420 ? M_TRAFFIC : M_TRAFFIC_FAR) + c->paint, &t);
        if (depth < 420) {
            shadow.x = t.x, shadow.z = t.z, shadow.yaw = t.yaw;
            sr_draw_object(M_SHADOW, &shadow);
        }
    }
}

/* ---- 光 --------------------------------------------------------------- */
static void add_light(long x, long y, long z, int image, int size, int alpha, int wet)
{
    struct sr_point *p = &points[light_count];
    struct light *l = &lights[light_count];

    if (light_count >= LIGHTS) return;
    p->x = x, p->y = y, p->z = z;
    l->image = image, l->size = size, l->alpha = alpha, l->wet = wet;
    light_count++;
}

static int ex, ez;             /* 街での視点の位置 */
static long view_x, view_z;

/* 視点の前にあって、建物に隠れていなければ奥行き。そうでなければ 0 */
static int seen(int x, int z)
{
    int dx = x - ex, dz = z - ez, depth = MUL(dx, view_x) + MUL(dz, view_z), side;

    if (depth < 14 || depth > 2000) return 0;
    side = MUL(dx, view_z) - MUL(dz, view_x);
    return absolute(side) <= depth * 3 / 4 + 80 && clear_view(ex, ez, dx, dz) ? depth : 0;
}

/* 動かない光。見えるかどうかは 4 コマに分けて調べ、見えるものを覚えておく */
#define GROUPS 4
#define KEPT 48
static struct fixed { short x, y, z, size, alpha; unsigned char image, wet; } kept[GROUPS][KEPT];
static int kept_count[GROUPS];

static void keep(int group, int x, int y, int z, int image, int size, int alpha, int wet)
{
    int depth;
    struct fixed *f = &kept[group][kept_count[group]];

    if (kept_count[group] >= KEPT || (depth = seen(x, z)) == 0) return;
    f->x = x & (WORLD - 1), f->y = y, f->z = z & (WORLD - 1);
    f->image = image, f->size = size, f->alpha = alpha * (2300 - depth) / 2300, f->wet = wet;
    kept_count[group]++;
}

static void survey_tile(int group, int tx, int tz)
{
    int cx = tx * TILE + 512, cz = tz * TILE + 512, dx = cx - ex, dz = cz - ez, k;
    int depth = MUL(dx, view_x) + MUL(dz, view_z), side = MUL(dx, view_z) - MUL(dz, view_x);
    int v, turn;

    if (depth < -620 || depth > 2300 || absolute(side) > absolute(depth) * 3 / 4 + 800) return;
    v = hash(tx & (TILES - 1), tz & (TILES - 1), 5) % BLOCKS, turn = v * 7 % 4;
    for (k = 0; k < LAMPS; k++)
        keep(group, cx + lamps[k].x, lamps[k].y, cz + lamps[k].z, lamps[k].color, lamps[k].size, 225, 1);
    for (k = 0; k < spot_count[v]; k++) {
        const struct spot *s = &spots[v][k];
        int x = turn == 0 ? s->x : turn == 1 ? s->z : turn == 2 ? -s->x : -s->z;
        int z = turn == 0 ? s->z : turn == 1 ? -s->x : turn == 2 ? -s->z : s->x;
        keep(group, cx + x, s->y, cz + z, s->color, s->size, s->y < -400 && (tick & 63) > 40 ? 40 : 130, s->y > -200);
    }
}

static void survey_signal(int group, int cx, int cz) /* 交差点 (cx,cz) の、こちらを向いた信号 */
{
    static const unsigned char image[3] = { L_GREEN, L_AMBER, L_RED };
    int k;
    for (k = 0; k < 4; k++) {
        int color = signal_color(k & 1), shift = (color - 1) * 8;
        if ((cx + dir_x[k] * 112 - ex) * dir_x[k] + (cz + dir_z[k] * 112 - ez) * dir_z[k] < 0) continue;
        keep(group, cx + dir_x[k] * 107 - dir_z[k] * (52 - shift), -71,
             cz + dir_z[k] * 107 + dir_x[k] * (52 - shift), image[color], 17, 255, 1);
    }
}

static void gather_lights(void)
{
    int px = pos_x >> 16, pz = pos_z >> 16, i, j, k;
    long fx = sr_sin(yaw), fz = sr_cos(yaw);
    static int last_view = -1, last_post = -1;
    int cut = view != last_view || post_x + post_z != last_post; /* 視点が飛んだら全部調べ直す */

    last_view = view, last_post = post_x + post_z;
    light_count = 0;
    ex = (pos_x + eye[0]) >> 16, ez = (pos_z + eye[2]) >> 16;
    view_x = sr_sin(look_yaw), view_z = sr_cos(look_yaw);

    for (k = 0; k < GROUPS; k++) {
        if (!cut && (tick & (GROUPS - 1)) != k) continue;
        kept_count[k] = 0;
        for (i = 0; i < 25; i++)
            if ((i & (GROUPS - 1)) == k) survey_tile(k, (px >> 10) + i % 5 - 2, (pz >> 10) + i / 5 - 2);
        for (i = 0; i < 9; i++)
            if ((i & (GROUPS - 1)) == k)
                survey_signal(k, ((px + 512) >> 10 << 10) + (i % 3 - 1) * TILE, ((pz + 512) >> 10 << 10) + (i / 3 - 1) * TILE);
    }
    for (i = 0; i < CARS; i++) { /* 車の光。こちらを向いていれば前照灯、背を向けていれば尾灯 */
        struct car *c = &cars[i];
        int x = px + between(c->x, px), z = pz + between(c->z, pz), fx_ = dir_x[c->dir], fz_ = dir_z[c->dir];
        int toward = (x - ex) * fx_ + (z - ez) * fz_ < 0, s, end = toward ? 21 : -21, slow = c->speed < c->wish - 300;
        int depth = seen(x + fx_ * end, z + fz_ * end);
        if (!depth) continue;
        for (s = -1; s <= 1; s += 2)
            add_light(SR_FIX(x + fx_ * end + fz_ * s * 6) - pos_x, SR_FIX(toward ? -5 : -6),
                      SR_FIX(z + fz_ * end - fx_ * s * 6) - pos_z, toward ? L_WHITE : L_RED,
                      toward ? 20 : slow ? 20 : 11, (toward ? 230 : slow ? 250 : 190) * (2300 - depth) / 2300, 1);
    }
    for (j = 0; j < GROUPS; j++)
        for (i = 0; i < kept_count[j]; i++) {
            const struct fixed *f = &kept[j][i];
            add_light(away(SR_FIX(f->x), pos_x), SR_FIX(f->y), away(SR_FIX(f->z), pos_z), f->image, f->size, f->alpha, f->wet);
        }
    if (view != DRIVER) { /* 自分の尾灯か前照灯 */
        long front = MUL(eye[0] >> 16, fx) + MUL(eye[2] >> 16, fz);
        int end = front < 0 ? -21 : 21, s;
        for (s = -1; s <= 1; s += 2)
            add_light((fx * end + fz * s * 5) * 4, SR_FIX(-6), (fz * end - fx * s * 5) * 4, front < 0 ? L_RED : L_WHITE,
                      front < 0 ? (braking ? 20 : 6) : 11, front < 0 ? (braking ? 255 : 110) : 220, 1);
    }
}

static void draw_lights(void)
{
    int n = light_count, i, total = n;

    for (i = 0; i < n; i++) { /* 映りこみは、路面の下に映った同じ光 */
        points[n + i] = points[i];
        points[n + i].y = -points[i].y;
    }
    for (i = 0; i < PUFFS && total < LIGHTS; i++)
        if (puffs[i].age) {
            points[n * 2 + total - n].x = puffs[i].x, points[n * 2 + total - n].y = -puffs[i].y;
            points[n * 2 + total - n].z = puffs[i].z;
            lights[total].image = I_PUFF, lights[total].size = 12 + (30 - puffs[i].age), lights[total].alpha = puffs[i].age * 6;
            lights[total++].wet = 0;
        }
    for (i = 0; i < SPARKS && total < LIGHTS; i++)
        if (sparks[i].age) {
            points[n * 2 + total - n].x = sparks[i].x, points[n * 2 + total - n].y = -sparks[i].y;
            points[n * 2 + total - n].z = sparks[i].z;
            lights[total].image = I_SPARK, lights[total].size = 3, lights[total].alpha = 255;
            lights[total++].wet = 0;
        }
    sr_project(points, dots, n + total);

    sr_layer(50);
    for (i = 0; i < n; i++) { /* ぬれた路面に、縦へ長くにじむ */
        const struct sr_dot *d = &dots[n + i];
        const struct light *l = &lights[i];
        long size;
        if (!l->wet || !d->depth || d->y > SCREEN + 60) continue;
        if (view == CHASE && d->x > 150 && d->x < 362 && d->y > 250 && d->y < 400) continue; /* 自分の車 */
        size = (long)l->size * d->depth / (NEAR_Z * 65536L / focal);
        if (size < 2) continue;
        sr_sprite_ex(l->image, d->x, d->y, size * 4, size * 26 > 2600 ? 2600 : size * 26, 0, l->alpha / 5, 1);
    }
    sr_layer(100);
    for (i = 0; i < total; i++) {
        const struct sr_dot *d = i < n ? &dots[i] : &dots[n + i];
        const struct light *l = &lights[i];
        long size;
        if (!d->depth) continue;
        size = (long)l->size * d->depth / (NEAR_Z * 65536L / focal);
        if (size < 3) size = 3;
        if (size > 120) size = 120; /* 目の前の光で画面を埋めない */
        size *= l->image == I_SPARK ? 32 : 8;
        sr_sprite_ex(l->image, d->x, d->y, size, size, 0, l->alpha, 1);
    }
    sr_layer(200);
}

static void draw_skids(void) /* タイヤの跡 */
{
    static struct sr_point p[SKIDS * 4];
    static struct sr_dot d[SKIDS * 4];
    int i, k;

    if (!skid_left) return;
    for (i = 0; i < SKIDS; i++)
        for (k = 0; k < 4; k++) {
            p[i * 4 + k].x = away(skids[i][k >> 1].x[k & 1], pos_x);
            p[i * 4 + k].y = SR_FIX(-1);
            p[i * 4 + k].z = away(skids[i][k >> 1].z[k & 1], pos_z);
        }
    sr_project(p, d, SKIDS * 4);
    for (i = 0; i < SKIDS - 1; i++) {
        int a = (skid_at + SKIDS - i) % SKIDS, b = (a + SKIDS - 1) % SKIDS;
        if (!skids[a][0].on || !skids[b][0].on) continue;
        for (k = 0; k < 2; k++) {
            const struct sr_dot *u = &d[a * 4 + k * 2], *v = &d[b * 4 + k * 2];
            short x[4], y[4];
            long depth = u->depth > v->depth ? u->depth : v->depth;
            if (!u[0].depth || !u[1].depth || !v[0].depth || !v[1].depth) continue;
            if (absolute(u->x) > 1500 || absolute(v->x) > 1500 || absolute(v->y) > 1500) continue;
            x[0] = u[0].x, x[1] = u[1].x, x[2] = v[1].x, x[3] = v[0].x;
            y[0] = u[0].y, y[1] = u[1].y, y[2] = v[1].y, y[3] = v[0].y;
            depth += depth >> 5;
            sr_shape(x, y, SR_RGB(1, 1, 2), 150, depth > 65535 ? 65535 : depth);
        }
    }
}

static void draw_meter(void)
{
    static char number[8], gear[4], line[40];
    int kmh = absolute(ahead) * 25 / 1024, g = ahead < 0 ? 0 : 1, low = 0, high = 1700, turn;
    static int shown;

    while (g && g < 6 && ahead > high) low = high - high / 4, high += 1650, g++;
    turn = g ? 9000 + (ahead - low) * 33000 / (high - low) : 9000 - ahead * 10;
    shown += (turn - shown) / 4;
    if ((tick & 3) == 0) {
        sprintf(number, "%3d", kmh);
        sprintf(gear, "%c", g ? '0' + g : 'R');
        sprintf(line, "%2d.%d FPS %4d POLY %3d LIGHTS", sr_stats.fps10 / 10, sr_stats.fps10 % 10, sr_stats.polygons, sr_stats.sprites);
    }
    sr_sprite_ex(I_METER, 436, 430, 256, 256, 0, 190, 0);
    sr_sprite_ex(I_NEEDLE, 436, 430, 256, 256, shown - 24576, 255, 0);
    sr_text(423, 452, SR_RGB(28, 31, 31), number);
    sr_text(418, 468, SR_RGB(28, 31, 31), "KM/H");
    sr_text(432, 400, SR_RGB(28, 31, 31), gear);
    sr_text(8, 488, SR_RGB(28, 31, 31), line);
}

/* ---- 全体 ------------------------------------------------------------- */
int main(void)
{
    int space, before = 1, i, result;

    result = sr_open(SCREEN); /* 68000 では、ここへ来る前に C の起動処理が止める */
    if (result != SR_OK) {
        printf(result == SR_NO_ENGINE ? "68030, Sylvia and Olivia are needed (xnr: --cpu 68030 --ext sylvia,olivia)\n"
                                      : "cannot start\n");
        return 1;
    }
    _iocs_b_putmes(3, 25, 15, 20, "BUILDING THE CITY");
    sr_fog(HAZE, 500, FAR_Z);
    sr_background(HAZE);
    sr_sun(SR_DEG(300), SR_DEG(28), 130);
    make_sky();
    make_pictures();
    i = make_models();
    if (i) {
        sr_close();
        printf("%d models failed\n", i);
        return 1;
    }
    road_line = 2 * TILE;
    pos_x = SR_FIX(road_line - 24), pos_z = SR_FIX(300);
    for (i = 0; i < CARS; i++) renew(&cars[i], 1);

    while (!(_iocs_bitsns(0) & 0x02)) {
        space = _iocs_bitsns(6) & 0x20;
        if (_iocs_bitsns(3) & 0x40) automatic = 1;
        if (space && !before) view = (view + 1) % VIEWS, view_locked = 1, post_on = 0;
        before = space;
        if (!view_locked) { /* 触らなければ視点も自動で変わる */
            int at = tick % 2600, now = at < 900 ? CHASE : at < 1300 ? ROADSIDE : at < 1700 ? DRIVER : at < 2100 ? CHASE : at < 2350 ? AROUND : ROADSIDE;
            if (now != view) view = now, post_on = 0, cam_yaw = yaw;
        }
        drive();
        move_cars();

        sr_begin();
        look();
        sr_sky_bands(sky, 32, 11);
        draw_cars();
        draw_city();
        draw_skids();
        gather_lights();
        draw_lights();
        draw_meter();
        sr_end();
        tick++;
    }
    sr_close();
    return 0;
}
