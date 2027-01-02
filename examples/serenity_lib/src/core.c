/* はじめと終わり、コマの進行、計算、視点 */
#include <x68k/dos.h>
#include <x68k/iocs.h>
#include "../serenity.h"
#include "regs.h"

struct sr_stats sr_stats;
volatile unsigned long sr_vblanks;
struct sr_camera_state sr_cam;
int sr_size, sr_solid;

static short sines[1024];
static int opened, stack, old_screen, old_keys;
static unsigned short seed = 0xACE1;
static unsigned long next_frame, since, updates;
static short sun[3];
static unsigned char ambient;
static long background;
static int waiting = 1;

static void __attribute__((interrupt)) on_vblank(void) { sr_vblanks++; }

/* ---- 計算 ------------------------------------------------------------- */
long sr_sin(int angle) { return sines[(angle & 0xFFFF) >> 6]; }
long sr_cos(int angle) { return sines[((angle + 16384) & 0xFFFF) >> 6]; }

int sr_random(int below)
{
    seed ^= seed << 7;
    seed ^= seed >> 9;
    seed ^= seed << 8;
    return below > 0 ? (int)((unsigned long)seed * (unsigned short)below >> 16) : 0;
}

int sr_root(unsigned long n)
{
    unsigned long root = 0, bit = 1UL << 30;

    while (bit > n) bit >>= 2;
    for (; bit; bit >>= 2) {
        if (n >= root + bit) {
            n -= root + bit;
            root = (root >> 1) + bit;
        } else
            root >>= 1;
    }
    return root;
}

/* sin の表を二分して、いちばん近い角度を探す */
int sr_angle(long x, long z)
{
    int low = 0, high = 16384, i;
    unsigned long ax = x < 0 ? -x : x, az = z < 0 ? -z : z;

    while (ax > 32767 || az > 32767) ax >>= 1, az >>= 1;
    if (!ax && !az) return 0;
    for (i = 0; i < 9; i++) { /* tan(a) < ax/az の間は大きくする */
        int middle = (low + high) / 2;
        if (MUL16(sr_sin(middle), az) < MUL16(sr_cos(middle), ax)) low = middle;
        else high = middle;
    }
    low = (low + high) / 2;
    if (z < 0) low = 32768 - low;
    return (x < 0 ? -low : low) & 0xFFFF;
}

static void make_sines(void)
{
    int i, k;

    for (i = 0; i <= 256; i++) { /* 級数。Q18 */
        long long x = (long long)i * 411775 / 256, xx = x * x >> 18, term = x, sum = x;
        for (k = 2; k <= 10; k += 2) {
            term = -(term * xx >> 18) / (k * (k + 1));
            sum += term;
        }
        sines[i] = sines[512 - i] = (sum + 8) >> 4;
        sines[(512 + i) & 1023] = sines[(1024 - i) & 1023] = -sines[i];
    }
}

/* ---- はじめと終わり ---------------------------------------------------- */
static int engines_are_there(int solid)
{
    unsigned char probe;
    int there = 1;

    /* 付いていないと、バスエラーになる機械と、値が残らないだけの機械がある */
    if (_dos_bus_err((void *)SYLVIA, &probe, 1)) return 0;
    if (solid) {
        if (_dos_bus_err((void *)OLIVIA, &probe, 1)) return 0;
        O_VP_CX = 0x1234;
        there = O_VP_CX == 0x1234;
        O_VP_CX = 0x2345;
        there &= O_VP_CX == 0x2345;
    }
    S_SPRITE_ID = 0x5A;
    there &= S_SPRITE_ID == 0x5A;
    S_SPRITE_ID = 0xA5;
    return there & (S_SPRITE_ID == 0xA5);
}

static int start(int size, int solid)
{
    if (opened) return SR_BUSY;
    if (size != 256 && size != 512) return SR_BAD;
    stack = _iocs_b_super(0);
    if (!engines_are_there(solid)) {
        if (stack > 0) _iocs_b_super(stack);
        return SR_NO_ENGINE;
    }
    old_screen = _iocs_crtmod(-1);
    _iocs_crtmod(size == 512 ? 8 : 10); /* 31kHz */
    if (_iocs_vdispst(on_vblank, 0, 1) != 0) {
        _iocs_crtmod(old_screen);
        if (stack > 0) _iocs_b_super(stack);
        return SR_BUSY;
    }
    old_keys = _dos_c_fnkmod(-1);
    _dos_c_fnkmod(3);
    _iocs_os_curof();
    _iocs_b_clr_al();
    opened = 1;
    sr_size = size;
    sr_solid = solid;
    waiting = 1;
    if (!sines[1]) make_sines();

    if (solid) {
        O_VP_X = O_VP_Y = 0;
        O_VP_W = O_VP_H = size;
        O_FLAGS = 0x0002;
        O_ALPHA = 255;
        O_BLEND_MODE = 0;
        O_COLOR_MOD = 0xFFFF;
        O_CMD = O_CLEAR;
        O_CMD = O_PRESENT; /* 前のプログラムのコマを捨てる */
        O_CMD = O_PRESENT;
    }
    background = 0;
    sr_sprite_reset();
    sr_scene_reset();
    sr_cam.far = 0;
    sr_fog(0, 0, 0);
    sr_lens(size * 3 / 4, 4);
    sr_sun(SR_DEG(-40), SR_DEG(45), 90);
    sr_camera(0, 0, 0, 0, 0, 0);
    sr_stats = (struct sr_stats){ 0 };
    since = next_frame = sr_vblanks;
    updates = 0;
    return SR_OK;
}

int sr_open(int size) { return start(size, 1); }
int sr_open_sprites(int size) { return start(size, 0); }

void sr_close(void)
{
    int id;

    if (!opened) return;
    if (sr_solid) O_CMD = O_PRESENT;
    for (id = 0; id < 128; id++) sr_model_free(id);
    S_CONTROL = S_CLEAR;
    _iocs_vdispst(0, 0, 0);
    _iocs_crtmod(old_screen);
    _dos_c_fnkmod(old_keys);
    _iocs_b_clr_al();
    _iocs_os_curon();
    while (_iocs_b_keysns()) _iocs_b_keyinp();
    opened = 0;
    if (stack > 0) _iocs_b_super(stack);
}

/* ---- コマ ------------------------------------------------------------- */
void sr_background(long color) { background = color; }
void sr_wait(int on) { waiting = on; }

void sr_begin(void)
{
    sr_scene_reset();
}

void sr_end(void)
{
    unsigned long now;

    if (sr_solid) {
        if (background >= 0) {
            O_CLEAR_COLOR = background;
            O_CMD = O_CLEAR;
        }
        sr_scene_flush();
    }
    sr_sprite_flush();

    now = sr_vblanks;
    if (waiting) {
        if (now != next_frame && updates) sr_stats.late += now - next_frame;
        while (sr_vblanks == now) /* 帰線の始まりで両方を切り替える */
            ;
    }
    if (sr_solid) O_CMD = O_PRESENT;
    S_CONTROL = S_PRESENT;
    next_frame = sr_vblanks;
    if (sr_solid) sr_stats.polygons = O_POLY_COUNT;
    sr_stats.overflow = sr_stats.polygons >= O_QUEUE;
    if (!updates++) since = next_frame;
    now = next_frame - since;
    if (now >= 55) {
        sr_stats.fps10 = (updates - 1) * 5546 / now / 10; /* 55.46 コマ/秒 */
        updates = 1;
        since = next_frame;
    }
}

/* ---- 視点と光 ---------------------------------------------------------- */
static void send_light(void)
{
    /* 立体を伸ばして望遠にするので、光も同じだけ伸ばす */
    int stretch = sr_cam.focal > 255 ? (long)sr_cam.focal * 64 / 255 : 64;
    long l[3];
    int i;

    l[0] = l[1] = l[2] = 0;
    for (i = 0; i < 3; i++) {
        l[0] -= MUL(sr_cam.right[i], sun[i]);
        l[1] -= MUL(sr_cam.down[i], sun[i]);
        l[2] -= MUL(sr_cam.front[i], sun[i]);
    }
    for (i = 0; i < 2; i++) l[i] = l[i] * stretch / 64;
    while (l[0] > 16384 || l[0] < -16384 || l[1] > 16384 || l[1] < -16384)
        l[0] /= 2, l[1] /= 2, l[2] /= 2;
    if (!sr_solid) return;
    O_LIGHT_X = l[0];
    O_LIGHT_Y = l[1];
    O_LIGHT_Z = l[2];
    O_AMBIENT = ambient;
    O_CMD = O_SET_LIGHT;
}

void sr_lens(int focal, int near)
{
    int half = sr_size / 2;

    if (focal < 16) focal = 16;
    if (focal > 1000) focal = 1000;
    if (near < 1) near = 1;
    if (near > 255) near = 255;
    sr_cam.focal = focal;
    sr_cam.near = near;
    sr_cam.edge = half * 256 / focal;
    sr_cam.spread = sr_root(65536UL + (unsigned long)sr_cam.edge * sr_cam.edge) + 1;
    sr_sprite_camera();
    if (!sr_solid) return;
    O_VP_CX = O_VP_CY = half;
    O_VP_DIST = (focal > 255 ? 255 : focal) << 8; /* 足りない分は視点の行列で */
    O_NEAR = SR_FIX(near);
    O_CMD = O_SET_PROJECTION;
}

void sr_sun(int yaw, int height, int ambient_)
{
    sun[0] = MUL(sr_sin(yaw), sr_cos(height));
    sun[1] = -sr_sin(height);
    sun[2] = MUL(sr_cos(yaw), sr_cos(height));
    ambient = ambient_;
    send_light();
}

void sr_fog(unsigned short color, int near, int far)
{
    sr_cam.fog_near = near;
    sr_cam.far = far;
    sr_sprite_camera();
    if (!sr_solid) return;
    O_FOG_COLOR = color;
    O_FOG_NEAR = SR_FIX(near);
    O_FOG_FAR = SR_FIX(far);
    O_CMD = O_SET_FOG;
}

void sr_rotation(long m[3][3], int yaw, int pitch, int roll)
{
    long sy = sr_sin(yaw), cy = sr_cos(yaw), sp = sr_sin(pitch), cp = sr_cos(pitch);
    long sr = sr_sin(roll), cr = sr_cos(roll), spsr = MUL(sp, sr), spcr = MUL(sp, cr);

    m[0][0] = MUL(cy, cr) + MUL(sy, spsr);
    m[0][1] = -MUL(cy, sr) + MUL(sy, spcr);
    m[0][2] = MUL(sy, cp);
    m[1][0] = MUL(cp, sr);
    m[1][1] = MUL(cp, cr);
    m[1][2] = -sp;
    m[2][0] = -MUL(sy, cr) + MUL(cy, spsr);
    m[2][1] = MUL(sy, sr) + MUL(cy, spcr);
    m[2][2] = MUL(cy, cp);
}

void sr_camera(long x, long y, long z, int yaw, int pitch, int roll)
{
    static long matrix[12];
    int stretch = sr_cam.focal > 255 ? (long)sr_cam.focal * 4096 / 255 : 0; /* Q12 */
    long m[3][3];
    int c;

    sr_rotation(m, yaw, pitch, roll);
    sr_cam.eye[0] = x;
    sr_cam.eye[1] = y;
    sr_cam.eye[2] = z;
    /* 視点の行列は向きの転置。位置は描くときに視点から引くので、広い世界でもあふれない */
    for (c = 0; c < 3; c++) {
        sr_cam.right[c] = m[c][0];
        sr_cam.down[c] = m[c][1];
        sr_cam.front[c] = m[c][2];
        matrix[c] = stretch ? MUL16(m[c][0], stretch) >> 10 : m[c][0] * 4;
        matrix[4 + c] = stretch ? MUL16(m[c][1], stretch) >> 10 : m[c][1] * 4;
        matrix[8 + c] = m[c][2] * 4;
    }
    if (!sr_solid) return;
    O_MAT_DST = 1;
    O_ARG_ADDR = (unsigned long)matrix;
    O_CMD = O_LOAD_MATRIX;
    O_CMD = O_SET_VIEW;
    send_light();
}

int sr_project(const struct sr_point *points, struct sr_dot *dots, int count)
{
    static struct point moved[64];
    int i, n;

    if (!sr_solid || count < 0) return SR_BAD;
    for (; count > 0; count -= n, dots += n) {
        n = count > 64 ? 64 : count;
        for (i = 0; i < n; i++, points++) {
            moved[i].x = points->x - sr_cam.eye[0];
            moved[i].y = points->y - sr_cam.eye[1];
            moved[i].z = points->z - sr_cam.eye[2];
        }
        O_ARG_ADDR = (unsigned long)moved;
        O_ARG_ADDR2 = (unsigned long)dots;
        O_ARG_COUNT = n;
        O_CMD = O_XFORM_POINTS;
    }
    return SR_OK;
}

void sr_camera_behind(long x, long y, long z, int yaw, int pitch, int roll, int back, int up)
{
    long fx = MUL(sr_sin(yaw), sr_cos(pitch)), fy = -sr_sin(pitch), fz = MUL(sr_cos(yaw), sr_cos(pitch));

    sr_camera(x - fx * back * 4, y - fy * back * 4 - SR_FIX(up), z - fz * back * 4, yaw, pitch, roll);
}
