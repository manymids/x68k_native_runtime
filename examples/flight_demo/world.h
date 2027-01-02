/* 世界の大きさと、ソース間で共有するもの */
#ifndef WORLD_H
#define WORLD_H

#include "serenity.h"

/* 世界: 64x64 マス、上下左右がつながる。1マス 128 単位(約 85m) */
#define CELLS 64
#define CELL 128
#define CHUNK_CELLS 8
#define CHUNKS (CELLS / CHUNK_CELLS)
#define CHUNK (CHUNK_CELLS * CELL)
#define WORLD (CELLS * CELL)

enum {
    M_TERRAIN = 0, /* から 64 個 */
    M_FIGHTER = 64, M_SHADOW, M_BASE, M_CARRIER, M_CLOUD, M_CLOUD2, M_CLOUD3,
    M_TREES /* から 127 まで */
};

extern short heights[CELLS][CELLS];      /* [z][x]。0 以下は海(深さ) */
extern unsigned char chunk_faces[CHUNKS * CHUNKS];
extern unsigned char chunk_trees[CHUNKS * CHUNKS]; /* 木のモデル番号。0 は木なし */
extern short base_x, base_z, ship_x, ship_z, peak_x, peak_z;

unsigned short rnd(void);
int height_at(int x, int z);   /* 世界の単位。海の上は 0 */
void make_world(void);
void make_models(void);

#endif
