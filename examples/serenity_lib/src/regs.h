/* Olivia と Sylvia のレジスタ。ライブラリの中だけで使う */
#ifndef SERENITY_REGS_H
#define SERENITY_REGS_H

#define R8(at) (*(volatile unsigned char *)(at))
#define R16(at) (*(volatile unsigned short *)(at))
#define R32(at) (*(volatile unsigned long *)(at))

/* ---- Olivia ---------------------------------------------------------- */
#define OLIVIA 0xEB5000
#define O_CMD R8(OLIVIA + 0x00)
#define O_ARG_ADDR R32(OLIVIA + 0x04)
#define O_ARG_COUNT R16(OLIVIA + 0x08)
#define O_MODEL_ID R8(OLIVIA + 0x0A)
#define O_MAT_DST R8(OLIVIA + 0x0C)
#define O_VP_CX R16(OLIVIA + 0x22)
#define O_VP_CY R16(OLIVIA + 0x24)
#define O_VP_DIST R16(OLIVIA + 0x26) /* 8.8。256 ドット未満しか入らない */
#define O_VP_W R16(OLIVIA + 0x28)
#define O_VP_H R16(OLIVIA + 0x2A)
#define O_NEAR R32(OLIVIA + 0x2C)
#define O_FOG_FAR R32(OLIVIA + 0x30)
#define O_LIGHT_X R16(OLIVIA + 0x34)
#define O_LIGHT_Y R16(OLIVIA + 0x36)
#define O_LIGHT_Z R16(OLIVIA + 0x38)
#define O_AMBIENT R8(OLIVIA + 0x3A)
#define O_FOG_COLOR R16(OLIVIA + 0x3C)
#define O_CLEAR_COLOR R16(OLIVIA + 0x3E)
#define O_FLAGS R16(OLIVIA + 0x40)
#define O_ALPHA R8(OLIVIA + 0x42)
#define O_POLY_COUNT R32(OLIVIA + 0x44)
#define O_VP_X R16(OLIVIA + 0x4C)
#define O_VP_Y R16(OLIVIA + 0x4E)
#define O_COLOR_MOD R16(OLIVIA + 0x50) /* 0xFFFF: 面の色のまま */
#define O_FOG_NEAR R32(OLIVIA + 0x54)
#define O_ARG_ADDR2 R32(OLIVIA + 0x58)

enum {
    O_UPLOAD = 0x01, O_LOAD_MATRIX = 0x11, O_SET_VIEW = 0x16, O_SET_PROJECTION = 0x17,
    O_SET_LIGHT = 0x18, O_SET_FOG = 0x19, O_XFORM_POINTS = 0x20, O_DRAW_MODEL = 0x30,
    O_DRAW_LIST = 0x31, O_DRAW_PRIMS = 0x32, O_CLEAR = 0x40, O_PRESENT = 0x41
};

struct vertex { short x, y, z; };
struct face {
    unsigned char corners, flags; /* flags bit 0: 光の影響を受けない */
    unsigned short color;
    short reserved[3];
    unsigned short index[4];
};
struct header {
    unsigned long magic;
    unsigned short vertices, faces, reserved, flags; /* flags bit 0: 両面 */
    unsigned long reserved2;
};
struct item { /* DRAW_LIST */
    unsigned short model, flags, ax, ay, az, scale;
    long x, y, z;
    unsigned short color;
    unsigned char alpha, reserved;
};
struct prim { /* DRAW_PRIMS: 画面の座標の多角形。z = 0 で奥行きを見ない */
    unsigned char type, corners;
    unsigned short color;
    unsigned char flags, alpha;
    unsigned short z;
    short x[4], y[4];
};
struct point { long x, y, z; };
struct dot { short x, y; unsigned short depth; };

#define SYLVIA 0xEB7000
#define S_CONTROL R8(SYLVIA + 0x00)
#define S_SPRITE_ID R8(SYLVIA + 0x02)
#define S_POSITION R32(SYLVIA + 0x04)
#define S_SCALE R32(SYLVIA + 0x08)
#define S_ANGLE R16(SYLVIA + 0x0C)
#define S_CENTER R32(SYLVIA + 0x0E)
#define S_FLAGS R8(SYLVIA + 0x12)
#define S_ALPHA R8(SYLVIA + 0x14)
#define S_DATA_ADDR R32(SYLVIA + 0x18) /* 上位 24 bit にアドレス */
#define S_DATA_SIZE R32(SYLVIA + 0x1C)
#define S_TRANSPARENT R16(SYLVIA + 0x20)
#define S_Z_ORDER R16(SYLVIA + 0x24)
#define S_BLEND_MODE R8(SYLVIA + 0x2A) /* 0: ふつう 1: 加算 */
#define S_STATUS R8(SYLVIA + 0x2C)

enum { S_CREATE = 0x01, S_UPDATE = 0x04, S_DRAW = 0x08, S_CLEAR = 0x10, S_PRESENT = 0x40 };

#define O_STATUS R16(OLIVIA + 0x02) /* bit 0: 成功 1: あふれた 2: 引数が悪い */
#define O_BLEND_MODE R8(OLIVIA + 0x43)
#define O_QUEUE 2048  /* 1コマの多角形 */
#define S_QUEUE 256   /* 1コマのスプライト */

/* ---- ライブラリの中で共有するもの --------------------------------------- */
/* 68000 の乗算命令1つで済む掛け算。MUL16 は両方とも -32768 から 32767、UMUL16 は 0 から 65535。
   ただの式で書くと、コンパイラが遅い 32 bit の関数に変えることがあるので、命令を指定する */
static inline long MUL16(short a, short b)
{
    long n = a;
    __asm__("muls.w %1,%0" : "+d"(n) : "dm"(b) : "cc");
    return n;
}
static inline unsigned long UMUL16(unsigned short a, unsigned short b)
{
    unsigned long n = a;
    __asm__("mulu.w %1,%0" : "+d"(n) : "dm"(b) : "cc");
    return n;
}
#define MUL(a, b) (MUL16(a, b) >> 14)

struct sr_camera_state {
    long right[3], down[3], front[3]; /* Q14 */
    long eye[3];
    int focal, near, far, fog_near;
    int edge;   /* 画面の端の傾き、Q8 */
    int spread; /* 視野の判定で半径に掛ける値、Q8 */
};
extern struct sr_camera_state sr_cam;
extern int sr_size;
extern int sr_solid; /* Olivia を使えるか */
extern short sr_radius[128]; /* モデルの大きさ。0 は未登録 */

int sr_root(unsigned long n);
void sr_scene_reset(void);
void sr_scene_flush(void);
void sr_sprite_reset(void);
void sr_sprite_flush(void);
void sr_sprite_camera(void);

#endif
