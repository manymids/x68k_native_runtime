/* 立体を組み立てて Olivia に登録する */
#include <stdlib.h>
#include "../serenity.h"
#include "regs.h"

short sr_radius[128];

static unsigned char *work;
static struct vertex *vertices;
static struct face *faces;
static int nv, nf, most_v, most_f, bad;

int sr_model_begin(int vertex_count, int face_count)
{
    free(work);
    work = 0;
    bad = 1;
    nv = nf = 0;
    if (vertex_count < 1 || vertex_count > 1024 || face_count < 1 || face_count > 1024) return SR_BAD;
    work = malloc(sizeof(struct header) + vertex_count * sizeof(struct vertex)
                  + face_count * sizeof(struct face));
    if (!work) return SR_FULL;
    vertices = (struct vertex *)(work + sizeof(struct header));
    faces = (struct face *)(vertices + vertex_count);
    most_v = vertex_count;
    most_f = face_count;
    bad = 0;
    return SR_OK;
}

int sr_vertex(int x, int y, int z)
{
    if (bad || nv >= most_v) return bad = 1, 0;
    vertices[nv].x = x;
    vertices[nv].y = y;
    vertices[nv].z = z;
    return nv++;
}

/* Olivia は画面で左回りの面だけを描く。外向きになるように頂点の順を決める */
static void add(int a, int b, int c, int d, int color, int flags, int x, int y, int z)
{
    struct vertex *p, *q, *r, *s;
    struct face *f;
    long ux, uy, uz, vx, vy, vz, nx, ny, nz, most;

    if (bad || nf >= most_f || a < 0 || b < 0 || c < 0 || a >= nv || b >= nv || c >= nv || d >= nv) {
        bad = 1;
        return;
    }
    p = &vertices[a], q = &vertices[b], r = &vertices[c], s = d < 0 ? p : &vertices[d];
    if (d < 0) { /* 三角形は2辺、四角形は対角線どうし */
        ux = q->x - p->x, uy = q->y - p->y, uz = q->z - p->z;
        vx = r->x - p->x, vy = r->y - p->y, vz = r->z - p->z;
    } else {
        ux = r->x - p->x, uy = r->y - p->y, uz = r->z - p->z;
        vx = s->x - q->x, vy = s->y - q->y, vz = s->z - q->z;
    }
    most = labs(ux) | labs(uy) | labs(uz) | labs(vx) | labs(vy) | labs(vz);
    while (most > 8191) /* 掛け算があふれない大きさに */
        ux /= 2, uy /= 2, uz /= 2, vx /= 2, vy /= 2, vz /= 2, most >>= 1;
    nx = uy * vz - uz * vy;
    ny = uz * vx - ux * vz;
    nz = ux * vy - uy * vx;
    while (labs(nx) > 8191 || labs(ny) > 8191 || labs(nz) > 8191) nx /= 2, ny /= 2, nz /= 2;
    if (nx * ((p->x + r->x) / 2 - x) + ny * ((p->y + r->y) / 2 - y)
        + nz * ((p->z + r->z) / 2 - z) < 0) {
        if (d < 0) x = b, b = c, c = x;
        else x = b, b = d, d = x;
    }
    f = &faces[nf++];
    f->corners = d < 0 ? 3 : 4;
    f->flags = flags;
    f->color = color;
    f->reserved[0] = f->reserved[1] = f->reserved[2] = 0;
    f->index[0] = a;
    f->index[1] = b;
    f->index[2] = c;
    f->index[3] = d < 0 ? a : d;
}

void sr_face(int a, int b, int c, int d, unsigned short color, int x, int y, int z)
{
    add(a, b, c, d, color, 0, x, y, z);
}

void sr_face_glow(int a, int b, int c, int d, unsigned short color, int x, int y, int z)
{
    add(a, b, c, d, color, 1, x, y, z);
}

void sr_box(int x0, int y0, int z0, int x1, int y1, int z1, unsigned short side, unsigned short top)
{
    static const unsigned char face[6][4] = {
        { 0, 1, 5, 4 }, { 0, 1, 3, 2 }, { 4, 5, 7, 6 }, { 0, 2, 6, 4 }, { 1, 3, 7, 5 }, { 2, 3, 7, 6 } };
    int i, v = nv;

    for (i = 0; i < 8; i++) sr_vertex(i & 1 ? x1 : x0, i & 2 ? y1 : y0, i & 4 ? z1 : z0);
    for (i = 0; i < 6; i++)
        add(v + face[i][0], v + face[i][1], v + face[i][2], v + face[i][3], i ? side : top, 0,
            (x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2);
}

void sr_ball(int x, int y, int z, int radius, int parts, unsigned short a, unsigned short b)
{
    int rows = parts / 2, first = nv, r, c;

    if (parts < 4) {
        bad = 1;
        return;
    }
    for (r = 0; r <= rows; r++)
        for (c = 0; c < parts; c++) {
            int down = (long)r * 32768 / rows, turn = (long)c * 65536 / parts;
            long wide = MUL(sr_sin(down), radius);
            sr_vertex(x + MUL(wide, sr_cos(turn)), y - MUL(sr_cos(down), radius),
                      z + MUL(wide, sr_sin(turn)));
        }
    for (r = 0; r < rows; r++)
        for (c = 0; c < parts; c++) {
            int n = (c + 1) % parts, up = first + r * parts, down = up + parts;
            add(up + c, up + n, down + n, down + c, (r + c) & 1 ? b : a, 0, x, y, z);
        }
}

void sr_floor(int size, int parts, unsigned short a, unsigned short b)
{
    int first = nv, x, z;

    for (z = 0; z <= parts; z++)
        for (x = 0; x <= parts; x++)
            sr_vertex((long)size * x / parts - size / 2, 0, (long)size * z / parts - size / 2);
    for (z = 0; z < parts; z++)
        for (x = 0; x < parts; x++) {
            int v = first + z * (parts + 1) + x;
            add(v, v + 1, v + parts + 2, v + parts + 1, (x + z) & 1 ? b : a, 0, 0, 1000, 0);
        }
}

int sr_tube(const short (*s)[5], int count, int sides, unsigned short up, unsigned short down)
{
    int first = nv, i, k;

    if (count < 2 || sides < 3) {
        bad = 1;
        return first;
    }
    for (i = 0; i < count; i++)
        for (k = 0; k < sides; k++) {
            int a = (2 * k + 1) * 32768L / sides;
            sr_vertex(s[i][1] + MUL(sr_cos(a), s[i][3]), s[i][2] + MUL(sr_sin(a), s[i][4]), s[i][0]);
        }
    for (i = 0; i + 1 < count; i++)
        for (k = 0; k < sides; k++) {
            int a = first + i * sides + k, b = first + i * sides + (k + 1) % sides;
            add(a, b, b + sides, a + sides, k < sides / 2 ? down : up, 0, (s[i][1] + s[i + 1][1]) / 2,
                (s[i][2] + s[i + 1][2]) / 2, (s[i][0] + s[i + 1][0]) / 2);
        }
    return first;
}

void sr_loft(const short (*s)[5], int count, int sides, unsigned short up, unsigned short down)
{
    int first = sr_tube(s, count, sides, up, down), i, k;

    if (bad) return;
    for (i = 0; i < count; i += count - 1) { /* 両端をふさぐ */
        int v = first + i * sides, inside = i ? count - 2 : 1;
        for (k = 1; k + 1 < sides; k += 2)
            add(v, v + k, v + k + 1, k + 2 < sides ? v + k + 2 : -1, up, 0,
                s[i][1], s[i][2], s[inside][0]);
    }
}

int sr_model_end(int id, int both_sides)
{
    struct header *h = (struct header *)work;
    unsigned long most = 0;
    int i, result = SR_BAD;

    if (sr_solid && !bad && nv && nf && id >= 0 && id < 128) {
        if (nv < most_v) /* 余った頂点の分だけ面を前に詰める */
            for (i = 0; i < nf; i++) ((struct face *)(vertices + nv))[i] = faces[i];
        for (i = 0; i < nv; i++) {
            long x = vertices[i].x / 2, y = vertices[i].y / 2, z = vertices[i].z / 2;
            unsigned long far = x * x + y * y + z * z;
            if (far > most) most = far;
        }
        h->magic = 0x4E33444D; /* "N3DM" */
        h->vertices = nv;
        h->faces = nf;
        h->reserved = 0;
        h->flags = both_sides != 0;
        h->reserved2 = 0;
        O_MODEL_ID = id;
        O_ARG_ADDR = (unsigned long)work;
        O_CMD = O_UPLOAD;
        if (O_STATUS & 1) {
            most = sr_root(most) * 2 + 4;
            sr_radius[id] = most > 32767 ? 32767 : most;
            result = SR_OK;
        }
    }
    free(work); /* Olivia が写し取ったので、もう要らない */
    work = 0;
    bad = 1;
    return result;
}

void sr_model_free(int id)
{
    if (id < 0 || id > 127 || !sr_radius[id]) return;
    O_MODEL_ID = id;
    O_CMD = 0x02;
    sr_radius[id] = 0;
}
