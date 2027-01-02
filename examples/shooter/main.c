/*
 * X68000 ゲームのひな形: 固定画面シューティング
 *
 *   矢印キー / ジョイスティック   移動
 *   SPACE, Z / Aボタン           発射、ゲーム開始
 *   ESC                          終了
 *
 * 1 フレームの流れは main() の while を見てください:
 *   垂直帰線を待つ -> 前フレームの結果を表示 -> 入力 -> 更新
 */
#include <stdio.h>
#include <x68k/dos.h>
#include <x68k/iocs.h>

/* ---- 画面 ---------------------------------------------------------- */
#define SCREEN_W 256
#define SCREEN_H 256
#define CRT_MODE 10 /* 256x256, 256色, 31kHz */
#define NO_WAIT 0x80000000 /* IOCS に垂直帰線を待たせない */
/* R,G,B は 0-31。X68000 の色は GGGGGRRRRRBBBBBI */
#define RGB(r, g, b) ((g) << 11 | (r) << 6 | (b) << 1)

/* ---- ゲームの調整はここ --------------------------------------------- */
#define PLAYER_SPEED 2
#define SHOT_SPEED 5
#define SHOT_INTERVAL 8 /* 連射の間隔(フレーム) */
#define MAX_SHOTS 8
#define MAX_ENEMIES 12
#define MAX_STARS 24
#define LIVES 3
#define INVINCIBLE 90 /* やられた後の無敵時間(フレーム) */

/* スプライト番号。小さいほど手前に出る(全部で128個) */
enum {
    SP_PLAYER = 0,
    SP_SHOT = SP_PLAYER + 1,
    SP_ENEMY = SP_SHOT + MAX_SHOTS,
    SP_STAR = SP_ENEMY + MAX_ENEMIES
};

/* ---- 絵 ------------------------------------------------------------ */
enum { PAT_PLAYER, PAT_ENEMY, PAT_SHOT, PAT_BOOM, PAT_STAR, PATTERNS };

/* '.' は透明、'1'-'9' はパレットの色番号 */
static const char *const art[PATTERNS][16] = {
    {   /* 自機 */
        ".......11.......", ".......11.......", "......1221......", "......1221......",
        "......1331......", ".....123321.....", ".....123321.....", "....12222221....",
        "4..1222222221..4", "4.122222222221.4", "4122222112222214", "1222211111122221",
        "12211.1551.11221", "111...1551...111", ".......55.......", ".......66......." },
    {   /* 敵 */
        "................", "...7........7...", "....7......7....", "...7777777777...",
        "..777777777777..", ".77711777711777.", ".77714777741777.", "7777777777777777",
        "7788888888888877", "7.788888888887.7", "7.7..........7.7", "7.77........77.7",
        "....77....77....", "...77......77...", "................", "................" },
    {   /* 弾 */
        ".......66.......", "......6116......", "......6116......", "......6116......",
        "......6116......", "......6116......", ".......66.......", ".......55.......",
        "................", "................", "................", "................",
        "................", "................", "................", "................" },
    {   /* 爆発 */
        "................", "..5....5.....5..", "...5...6....5...", "....5.56.5.5....",
        ".....566665.....", "..5.56611665....", "...5661111665...", ".55661111116655.",
        "...5661111665.55", "....56611665....", "..5.5566665.5...", ".5...5.65....5..",
        "....5..6.5......", "...5...5..5.....", ".......5........", "................" },
    {   /* 星 */
        "9...............", "................", "................", "................",
        "................", "................", "................", "................",
        "................", "................", "................", "................",
        "................", "................", "................", "................" },
};

static const unsigned short palette[10] = {
    0,
    RGB(31, 31, 31), /* 1 白 */
    RGB(10, 18, 31), /* 2 青 */
    RGB(0, 31, 31),  /* 3 水色 */
    RGB(31, 6, 6),   /* 4 赤 */
    RGB(31, 14, 0),  /* 5 橙 */
    RGB(31, 31, 0),  /* 6 黄 */
    RGB(8, 28, 8),   /* 7 緑 */
    RGB(4, 16, 6),   /* 8 暗い緑 */
    RGB(16, 16, 20), /* 9 灰 */
};

/* art の1枚を PCG の並び(左半分の8x16、右半分の8x16、1ドット4bit)に変える */
static void define_pattern(int code, const char *const rows[16])
{
    static unsigned short pcg[64];
    int half, y, x;
    unsigned short *out = pcg;

    for (half = 0; half < 2; half++)
        for (y = 0; y < 16; y++)
            for (x = 0; x < 8; x += 4) {
                const char *p = rows[y] + half * 8 + x;
                int i, word = 0;
                for (i = 0; i < 4; i++)
                    word = word << 4 | (p[i] == '.' ? 0 : p[i] - '0');
                *out++ = word;
            }
    _iocs_sp_defcg(code, 1, pcg);
}

static void video_init(void)
{
    int i;

    _iocs_crtmod(CRT_MODE);
    _dos_c_fnkmod(3); /* ファンクションキーの行を消す */
    _iocs_os_curof(); /* _B_CUROFF だと _B_PUTMES がカーソルを戻す */
    _iocs_b_clr_al();
    _iocs_sp_init();
    for (i = 0; i < 10; i++)
        _iocs_spalet(NO_WAIT | i, 1, palette[i]);
    for (i = 0; i < PATTERNS; i++)
        define_pattern(i, art[i]);
    _iocs_sp_on();
}

static void video_end(void)
{
    _iocs_sp_off();
    _iocs_crtmod(16); /* 768x512 に戻す */
    _dos_c_fnkmod(0);
    _iocs_b_clr_al();
    _iocs_os_curon();
}

/* 垂直帰線の始まりを待つ。MFP を直接読むのでスーパーバイザモードが必要 */
static void wait_vblank(void)
{
    volatile unsigned char *gpip = (volatile unsigned char *)0xE88001;

    while (!(*gpip & 0x10)) /* まだ前の帰線期間 */
        ;
    while (*gpip & 0x10) /* 表示期間 */
        ;
}

/* スプライトの座標は画面の左上が (16,16)。(0,0) に置くと隠れる */
static void put_sprite(int number, int pattern, int x, int y)
{
    _iocs_sp_regst(number, NO_WAIT, x + 16, y + 16, 1 << 8 | pattern, 3);
}

static void hide_sprite(int number)
{
    _iocs_sp_regst(number, NO_WAIT, 0, 0, 0, 0);
}

/* 32桁 x 16行 */
static void put_text(int color, int col, int row, const char *text)
{
    _iocs_b_putmes(color, col, row, 31 - col, text);
}

/* ---- 音(FM音源 OPM) ----------------------------------------------- */
enum { SE_SHOT = 0, SE_BOOM = 1 }; /* チャンネル番号を兼ねる */

static void sound_voice(int ch, int multiple, int decay, int feedback)
{
    int op;

    _iocs_opmset(0x20 + ch, 0xC0 | feedback << 3 | 4); /* 左右, CON=4 */
    _iocs_opmset(0x38 + ch, 0);
    for (op = 0; op < 4; op++) {
        int slot = ch + op * 8;     /* M1, M2, C1, C2 の順 */
        int carrier = op >= 2;
        _iocs_opmset(0x40 + slot, carrier ? 1 : multiple);
        _iocs_opmset(0x60 + slot, carrier ? 12 : 20); /* 音量(0が最大) */
        _iocs_opmset(0x80 + slot, 31);                /* AR */
        _iocs_opmset(0xA0 + slot, decay);             /* D1R */
        _iocs_opmset(0xC0 + slot, decay);             /* D2R */
        _iocs_opmset(0xE0 + slot, 0xFF);              /* D1L, RR */
    }
}

static void sound_init(void)
{
    sound_voice(SE_SHOT, 2, 18, 3);
    sound_voice(SE_BOOM, 13, 13, 7);
}

static void sound_play(int ch, int key)
{
    _iocs_opmset(0x08, ch);        /* キーオフ */
    _iocs_opmset(0x28 + ch, key);  /* 音程: 上位3bitがオクターブ */
    _iocs_opmset(0x08, 0x78 | ch); /* キーオン */
}

static void sound_end(void)
{
    _iocs_opmset(0x08, SE_SHOT);
    _iocs_opmset(0x08, SE_BOOM);
}

/* ---- 入力 ---------------------------------------------------------- */
enum { IN_UP = 1, IN_DOWN = 2, IN_LEFT = 4, IN_RIGHT = 8, IN_FIRE = 16, IN_QUIT = 32 };

static int read_input(void)
{
    int in = 0;
    int keys = _iocs_bitsns(7);
    int stick = ~_iocs_joyget(0); /* 押すと 0 になるので反転 */

    if (keys & 0x08 || stick & 0x04) in |= IN_LEFT;
    if (keys & 0x10 || stick & 0x01) in |= IN_UP;
    if (keys & 0x20 || stick & 0x08) in |= IN_RIGHT;
    if (keys & 0x40 || stick & 0x02) in |= IN_DOWN;
    if (_iocs_bitsns(6) & 0x20 || _iocs_bitsns(5) & 0x04 || stick & 0x20) in |= IN_FIRE;
    if (_iocs_bitsns(0) & 0x02) in |= IN_QUIT;
    return in;
}

/* ---- ゲーム本体 ---------------------------------------------------- */
enum { TITLE, PLAYING, GAME_OVER };

struct object {
    short active; /* 敵だけ: 2以上は爆発の残りフレーム */
    short x, y, dx, dy;
};

static struct object shots[MAX_SHOTS], enemies[MAX_ENEMIES], stars[MAX_STARS];
static short scene, player_x, player_y, lives, safe, cooldown, spawn, text_dirty;
static long score, high_score;
static unsigned short seed = 0xACE1;

static unsigned short rnd(void)
{
    seed ^= seed << 7;
    seed ^= seed >> 9;
    seed ^= seed << 8;
    return seed;
}

static void change_scene(int next)
{
    scene = next;
    text_dirty = 1;
}

static void start_game(void)
{
    int i;

    for (i = 0; i < MAX_SHOTS; i++) shots[i].active = 0;
    for (i = 0; i < MAX_ENEMIES; i++) enemies[i].active = 0;
    player_x = SCREEN_W / 2 - 8;
    player_y = SCREEN_H - 40;
    lives = LIVES;
    score = 0;
    safe = INVINCIBLE;
    cooldown = 0;
    spawn = 30;
    change_scene(PLAYING);
}

static void fire(void)
{
    int i;

    for (i = 0; i < MAX_SHOTS; i++)
        if (!shots[i].active) {
            shots[i].active = 1;
            shots[i].x = player_x;
            shots[i].y = player_y - 8;
            cooldown = SHOT_INTERVAL;
            sound_play(SE_SHOT, 0x5A);
            return;
        }
}

static void spawn_enemy(void)
{
    int i;

    for (i = 0; i < MAX_ENEMIES; i++)
        if (!enemies[i].active) {
            enemies[i].active = 1;
            enemies[i].x = rnd() % (SCREEN_W - 16);
            enemies[i].y = -15;
            enemies[i].dx = rnd() % 3 - 1;
            enemies[i].dy = 1 + (rnd() & 1);
            return;
        }
}

static int near(int ax, int ay, int bx, int by, int distance)
{
    int dx = ax - bx, dy = ay - by;
    return dx > -distance && dx < distance && dy > -distance && dy < distance;
}

static void explode(struct object *enemy)
{
    enemy->active = 16;
    sound_play(SE_BOOM, 0x1A);
}

static void update_playing(int in)
{
    int i, j;

    if (in & IN_LEFT && player_x > 0) player_x -= PLAYER_SPEED;
    if (in & IN_RIGHT && player_x < SCREEN_W - 16) player_x += PLAYER_SPEED;
    if (in & IN_UP && player_y > 32) player_y -= PLAYER_SPEED;
    if (in & IN_DOWN && player_y < SCREEN_H - 16) player_y += PLAYER_SPEED;
    if (cooldown) cooldown--;
    if (safe) safe--;
    if (in & IN_FIRE && !cooldown) fire();

    for (i = 0; i < MAX_SHOTS; i++)
        if (shots[i].active && (shots[i].y -= SHOT_SPEED) < -8)
            shots[i].active = 0;

    if (--spawn <= 0) {
        spawn_enemy();
        /* 得点が増えるほど速く出る */
        spawn = score < 3000 ? 40 - score / 100 : 10;
    }

    for (i = 0; i < MAX_ENEMIES; i++) {
        struct object *e = &enemies[i];

        if (!e->active) continue;
        if (e->active > 1) { /* 爆発中 */
            if (--e->active == 1) e->active = 0;
            continue;
        }
        e->x += e->dx;
        e->y += e->dy;
        if (e->x <= 0 || e->x >= SCREEN_W - 16) e->dx = -e->dx;
        if (e->y >= SCREEN_H) {
            e->active = 0;
            continue;
        }
        for (j = 0; j < MAX_SHOTS; j++)
            if (shots[j].active && near(shots[j].x, shots[j].y, e->x, e->y, 11)) {
                shots[j].active = 0;
                explode(e);
                score += 100;
                if (score > high_score) high_score = score;
                text_dirty = 1;
                break;
            }
        if (e->active == 1 && !safe && near(player_x, player_y, e->x, e->y, 11)) {
            explode(e);
            safe = INVINCIBLE;
            text_dirty = 1;
            if (--lives == 0) change_scene(GAME_OVER);
        }
    }
}

static void update_stars(void)
{
    int i;

    for (i = 0; i < MAX_STARS; i++)
        if ((stars[i].y += stars[i].dy) >= SCREEN_H) {
            stars[i].y = 0;
            stars[i].x = rnd() & 255;
        }
}

/* ---- 表示 ---------------------------------------------------------- */
static void draw(void)
{
    int i;

    if (scene == PLAYING && !(safe & 4)) /* 無敵中は点滅 */
        put_sprite(SP_PLAYER, PAT_PLAYER, player_x, player_y);
    else
        hide_sprite(SP_PLAYER);
    for (i = 0; i < MAX_SHOTS; i++)
        if (shots[i].active) put_sprite(SP_SHOT + i, PAT_SHOT, shots[i].x, shots[i].y);
        else hide_sprite(SP_SHOT + i);
    for (i = 0; i < MAX_ENEMIES; i++)
        if (enemies[i].active)
            put_sprite(SP_ENEMY + i, enemies[i].active > 1 ? PAT_BOOM : PAT_ENEMY,
                       enemies[i].x, enemies[i].y);
        else hide_sprite(SP_ENEMY + i);
    for (i = 0; i < MAX_STARS; i++)
        put_sprite(SP_STAR + i, PAT_STAR, stars[i].x, stars[i].y);

    /* 文字は遅いので、変わったときだけ書く */
    if (text_dirty) {
        char line[40];

        text_dirty = 0;
        sprintf(line, "SCORE %06ld  HI %06ld  x%d", score, high_score, lives);
        put_text(3, 1, 0, line);
        put_text(3, 0, 6, scene == TITLE ? "         X68000 SHOOTER" :
                          scene == GAME_OVER ? "           GAME OVER" : "");
        put_text(3, 0, 9, scene == PLAYING ? "" : "       PUSH SPACE TO START");
        put_text(3, 0, 11, scene == PLAYING ? "" : "           ESC: QUIT");
    }
}

int main(void)
{
    int i, in = 0, before, ssp;

    ssp = _iocs_b_super(0); /* スーパーバイザモードへ */
    video_init();
    sound_init();
    for (i = 0; i < MAX_STARS; i++) {
        stars[i].x = rnd() & 255;
        stars[i].y = rnd() & 255;
        stars[i].dy = 1 + i % 3;
    }
    lives = LIVES;
    change_scene(TITLE);

    while (!(in & IN_QUIT)) {
        wait_vblank();
        draw();

        before = in;
        in = read_input();
        rnd(); /* 待っている間も乱数を進める */
        update_stars();
        if (scene == PLAYING)
            update_playing(in);
        else if (in & ~before & IN_FIRE)
            start_game();
    }

    sound_end();
    video_end();
    while (_iocs_b_keysns()) _iocs_b_keyinp(); /* たまったキーを捨てる */
    if (ssp > 0) _iocs_b_super(ssp); /* ユーザーモードへ戻る */
    return 0;
}
