/* 街の大きさと、ソース間で共有するもの */
#ifndef CITY_H
#define CITY_H

#include "serenity.h"

/* 8 単位が 1m。街は 8x8 の区画で、上下左右がつながる。道路の中心は 1024 の倍数にある */
#define TILES 8
#define TILE 1024
#define WORLD (TILES * TILE)
#define ROAD 96  /* 道路の幅の半分。片側2車線、左側通行 */
#define KERB 416 /* 区画の中心から歩道の端まで */
#define WALL 372 /* 区画の中心から建物の面まで */

#define BLOCKS 12 /* 建物の並びの種類 */
#define PAINTS 6  /* ほかの車の種類 */
enum {
    M_BLOCK = 0,               /* 近い区画。窓が細かい */
    M_BLOCK_FAR = BLOCKS,      /* 遠い区画 */
    M_GROUND = BLOCKS * 2, M_GROUND_FAR, M_POOLS, M_SIGNAL,
    M_PLAYER, M_WHEEL, M_SHADOW, M_BEAM,
    M_TRAFFIC,                 /* から PAINTS 個 */
    M_TRAFFIC_FAR = M_TRAFFIC + PAINTS
};

/* 絵の番号。光の色を兼ねる */
enum { L_WHITE = 1, L_SODIUM, L_RED, L_GREEN, L_CYAN, L_PINK, L_AMBER, I_SPARK, I_PUFF, I_METER, I_NEEDLE };

#define LAMPS 12
#define SPOTS 8
struct spot { short x, y, z; unsigned char color, size; };
extern struct spot lamps[LAMPS];             /* 街灯。区画の中心から */
extern struct spot spots[BLOCKS][SPOTS];     /* 看板と屋上の光 */
extern unsigned char spot_count[BLOCKS];

int hash(int a, int b, int c); /* 0-255 */
int make_models(void);         /* 作れなかったモデルの数 */

#endif
