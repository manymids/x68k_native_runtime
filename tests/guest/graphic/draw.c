/* The IOCS graphic calls in every colour depth, with random places inside and
   outside the window, then the text plane drawing and copy calls. The same
   file runs on M0 and on M3. Results and sums of the VRAM go to a table. $FE4
   holds its address, $FE8 its length, and $FE0 gets `DRAW` at the end.

   The 6x12 shapes of single bytes are in the IPL ROM, which M3 does not have,
   so the smallest text has only shapes that come from the CGROM. */
#include <x68k/dos.h>

#define W16(address) (*(volatile unsigned short *)(address))
#define W8(address) (*(volatile unsigned char *)(address))
#define W32(address) (*(volatile unsigned long *)(address))

static unsigned long table[9000];
static unsigned long *next = table;
static unsigned long seed = 0x2468ace1;
static unsigned long d[8];
static unsigned short block[16];
static unsigned short work[16384];
static unsigned short image[4200];

static unsigned long call(int function, const void *pointer)
{
    d[0] = function;
    __asm__ volatile("lea %0,%%a2\n\tmove.l %1,%%a1\n\tmovem.l (%%a2),%%d0-%%d4\n\t"
                     "trap #15\n\tmove.l %%d0,(%%a2)"
                     : "+m"(d)
                     : "g"(pointer)
                     : "d0", "d1", "d2", "d3", "d4", "a0", "a1", "a2", "cc", "memory");
    return d[0];
}

static unsigned long random(void)
{
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    return seed;
}

static int below(int limit)
{
    return (int)((random() >> 8) & 0x7fff) % limit;
}

/* Two running sums over long words, so that the order matters. */
static void sum(unsigned long from, long words)
{
    unsigned long first = 0, second = 0;

    __asm__ volatile("move.l %2,%%a0\n\tmove.l %3,%%d2\n"
                     "1:\tadd.l (%%a0)+,%0\n\tadd.l %0,%1\n\tsubq.l #1,%%d2\n\tbne.s 1b"
                     : "+d"(first), "+d"(second)
                     : "g"(from), "g"(words)
                     : "d2", "a0", "cc", "memory");
    *next++ = first;
    *next++ = second;
}

/* All that the chip holds, whatever the depth is. */
static void sum_graphics(void)
{
    unsigned short mode = W16(0xe80028);

    W16(0xe80028) = mode | 0x0800;
    sum(0xc00000, 0x20000);
    W16(0xe80028) = mode;
}

static int size, colors;

static int near(void)
{
    switch (below(6)) {
    case 0:
        return below(size * 2) - size / 2;
    case 1:
        return below(8) - 4;
    case 2:
        return size - 4 + below(8);
    }
    return below(size);
}

static unsigned int color(void)
{
    return colors ? below(colors) : (unsigned int)(random() >> 9);
}

static unsigned int style(void)
{
    static const unsigned short styles[] = {0xffff, 0xffff, 0xaaaa, 0xf0f0, 0x8001, 0xff18};

    return styles[below(6)];
}

static void window(int whole)
{
    int a = below(size), b = below(size), c = below(size), e = below(size);

    d[1] = whole ? 0 : a < b ? a : b;
    d[2] = whole ? 0 : c < e ? c : e;
    d[3] = whole ? size - 1 : a < b ? b : a;
    d[4] = whole ? size - 1 : c < e ? e : c;
    *next++ = call(0xb4, 0);
}

static void step(void)
{
    static const char *const texts[] = {"X68000", "\x8a\xbf\x8e\x9a" "A", "\xb6\xc5 z", "q"};
    static const char *const small[] = {"\x8a\xbf\x8e\x9a", "\xf1" "A" "\xf3" "b"};
    int kind = below(26), i;

    for (i = 0; i < 16; i++) {
        block[i] = 0;
    }
    switch (kind) {
    case 0:
        d[1] = below(6) - 1;
        *next++ = call(0xb1, 0);                  /* _APAGE */
        return;
    case 1:
        d[1] = below(18);
        *next++ = call(0xb2, 0);                  /* _VPAGE */
        *next++ = W16(0xe82600);
        return;
    case 2:
        d[1] = below(17);
        d[2] = below(1100);
        d[3] = below(600);
        *next++ = call(0xb3, 0);                  /* _HOME */
        return;
    case 3:
        window(below(3));
        return;
    case 4:
        d[1] = below(1100);
        d[2] = d[3] = d[4] = below(600);
        *next++ = call(0xb4, 0);                  /* _WINDOW */
        window(1);
        return;
    case 5:
        if (below(4) == 0) {
            *next++ = call(0xb5, 0);              /* _WIPE */
        }
        return;
    case 6:
    case 7:
        block[0] = near();
        block[1] = near();
        block[2] = colors && below(9) == 0 ? colors : color();
        *next++ = call(0xb6, block);              /* _PSET */
        *next++ = call(0xb7, block);              /* _POINT */
        *next++ = block[2];
        return;
    case 8:
    case 9:
    case 10:
    case 11:
        block[0] = near();
        block[1] = near();
        block[2] = below(5) ? near() : block[0];
        block[3] = below(5) ? near() : block[1];
        block[4] = color();
        block[5] = style();
        *next++ = call(0xb8, block);              /* _LINE */
        return;
    case 12:
    case 13:
        block[0] = near();
        block[1] = near();
        block[2] = below(5) ? near() : block[0];
        block[3] = below(5) ? near() : block[1];
        block[4] = color();
        block[5] = style();
        *next++ = call(0xb9, block);              /* _BOX */
        return;
    case 14:
    case 15:
        block[0] = near();
        block[1] = near();
        block[2] = below(3) ? block[0] + below(60) : near();
        block[3] = below(3) ? block[1] + below(60) : near();
        block[4] = color();
        *next++ = call(0xba, block);              /* _FILL */
        return;
    case 16:
    case 17:
    case 18:
        block[0] = near();
        block[1] = near();
        block[2] = below(4) ? below(120) : below(700);
        block[3] = color();
        block[4] = below(3) ? 0 : below(760) - 380;
        block[5] = below(3) && !block[4] ? 360 : below(760) - 380;
        block[6] = below(2) ? 256 : below(900);
        *next++ = call(0xbb, block);              /* _CIRCLE */
        return;
    case 19:
        block[0] = below(size);
        block[1] = below(size);
        block[2] = color();
        *(unsigned long *)(block + 3) = (unsigned long)work;
        *(unsigned long *)(block + 5) = (unsigned long)(work + 16384);
        *next++ = call(0xbc, block);              /* _PAINT */
        return;
    case 20:
    case 21:
        block[0] = near();
        block[1] = near();
        *(unsigned long *)(block + 2) = (unsigned long)texts[below(4)];
        block[4] = (below(4) << 8) | below(4);
        block[5] = color();
        block[6] = (below(4) << 8) | below(5);
        if (block[6] < 0x100) {
            *(unsigned long *)(block + 2) = (unsigned long)small[below(2)];
        }
        *next++ = call(0xbd, block);              /* _SYMBOL */
        return;
    }
    block[0] = below(6) ? below(size) : near();
    block[1] = below(6) ? below(size) : near();
    block[2] = block[0] + below(70) - 8;
    block[3] = block[1] + below(70) - 8;
    *(unsigned long *)(block + 4) = (unsigned long)image;
    *(unsigned long *)(block + 6) = (unsigned long)(image + 4200) - 1;
    *next++ = call(kind < 24 ? 0xbe : 0xbf, block); /* _GETGRM, _PUTGRM */
}

static void graphics(int mode, int steps)
{
    static const short depth[] = {16, 16, 256, 0};
    int i;

    size = mode < 4 || mode == 16 ? 1024 : 512;
    colors = mode == 16 ? 16 : depth[mode >> 2];
    d[1] = mode;
    call(0x10, 0);
    block[0] = block[1] = block[2] = 1;
    *next++ = call(0xb6, block);                  /* refused before _G_CLR_ON */
    d[1] = 1;
    d[2] = 0xffffffff;
    *next++ = call(0x94, 0);
    *next++ = call(0x90, 0) & 0xffff;             /* _G_CLR_ON */
    *next++ = W16(0xe80028);
    *next++ = W16(0xe82400);
    *next++ = W16(0xe82600);
    sum(0xe82000, 128);
    sum(0x95c, 5);
    for (i = 0; i < 12; i++) {
        d[1] = random() >> 7;                     /* _GPALET */
        d[2] = below(3) ? random() >> 5 & 0xffff : 0xffffffff;
        *next++ = call(0x94, 0);
        d[1] = below(16);
        d[2] = below(3) ? random() >> 5 & 0xffff : 0xffffffff;
        *next++ = call(0x94, 0);
    }
    sum(0xe82000, 128);
    window(1);
    for (i = 0; i < steps; i++) {
        step();
        if (i % 20 == 19) {
            sum_graphics();
        }
    }
    sum(0x95c, 5);

    /* Dots and window edges the guest writes by itself, seen by the calls. */
    for (i = 0; i < 8; i++) {
        window(1);
        block[0] = below(size);
        block[1] = below(size);
        W16(W32(0x95c) + block[1] * W32(0x960) + block[0] * 2) = color();
        *next++ = call(0xb7, block);
        *next++ = block[2];
        W16(0x968) = below(size / 2);
        W16(0x96a) = below(size / 2);
        W16(0x96c) = size / 2 + below(size / 2);
        W16(0x96e) = size / 2 + below(size / 2);
        block[2] = color();
        *(unsigned long *)(block + 3) = (unsigned long)work;
        *(unsigned long *)(block + 5) = (unsigned long)(work + 16384);
        *next++ = call(0xbc, block);
        block[2] = below(size);
        block[3] = below(size);
        block[4] = color();
        block[5] = style();
        *next++ = call(0xb8, block);
    }
    sum_graphics();

    /* The CRTC's own clear of some pages, from the scroll position. */
    d[1] = 0;
    d[2] = below(512);
    d[3] = below(512);
    *next++ = call(0xb3, 0);
    W16(0xe8002a) = below(16);
    W16(0xe80480) = 2;
    while (!(W16(0xe80480) & 2)) {
    }
    while (W16(0xe80480) & 2) {
    }
    W16(0xe8002a) = 0x33;
    sum_graphics();
}

/* A call with both A1 and A2. D0 to D3 and how far the two moved go to the
   table. */
static void pair(int function, void *first, void *second)
{
    static unsigned long regs[6];

    regs[0] = function;
    regs[1] = d[1];
    regs[2] = d[2];
    regs[3] = d[3];
    regs[4] = (unsigned long)first;
    regs[5] = (unsigned long)second;
    __asm__ volatile("lea %0,%%a3\n\tmovem.l (%%a3),%%d0-%%d3/%%a1-%%a2\n\ttrap #15\n\t"
                     "movem.l %%d0-%%d3/%%a1-%%a2,(%%a3)"
                     : "+m"(regs)
                     :
                     : "d0", "d1", "d2", "d3", "a0", "a1", "a2", "a3", "cc", "memory");
    *next++ = regs[0];
    *next++ = regs[1];
    *next++ = regs[2];
    *next++ = regs[3];
    *next++ = regs[4] - (unsigned long)first;
    *next++ = regs[5] - (unsigned long)second;
}

/* D0 of $1A, $1B and $D3 to $D8 is what the routine left there. The ROM and
   IOCS.X differ, so it is not in the table. */
static void text_step(void)
{
    static unsigned short clip[4];
    int kind = below(16), i;

    block[0] = below(4);
    block[1] = below(900) - 60;
    block[2] = below(600) - 40;
    block[3] = below(8) ? below(300) : below(1100);
    block[4] = below(8) ? below(200) : below(1100);
    block[5] = random() >> 6;
    switch (kind) {
    case 0:
    case 1:
        block[4] = block[5];
        call(0xd3, block);                        /* _TXXLINE */
        return;
    case 2:
    case 3:
        block[4] = block[5];
        call(0xd4, block);                        /* _TXYLINE */
        return;
    case 4:
        call(0xd6, block);                        /* _TXBOX */
        return;
    case 5:
    case 6:
        call(0xd7, block);                        /* _TXFILL */
        return;
    case 7:
    case 8:
        call(0xd8, block);                        /* _TXREV */
        return;
    case 9:
        d[1] = 1 << below(4);
        *next++ = call(0x15, 0);                  /* _TCOLOR for the next ones */
        return;
    case 10:
    case 11:
        image[0] = 1 + below(130);
        image[1] = 1 + below(60);
        d[1] = below(800);
        d[2] = below(600);
        call(0x1a, image);                        /* _TEXTGET */
        return;
    case 12:
    case 13:
        d[1] = below(800);
        d[2] = below(600);
        call(0x1b, image);                        /* _TEXTPUT */
        return;
    case 14:
        d[1] = below(800) - 60;
        d[2] = below(600) - 30;
        clip[0] = below(400);
        clip[1] = below(300);
        clip[2] = clip[0] + below(400);
        clip[3] = clip[1] + below(300);
        pair(0x1c, image, clip);                  /* _CLIPPUT */
        return;
    }
    i = 1 + below(40);                            /* _TXRASCPY */
    d[1] = (below(120) + 45) << 8 | (below(120) + 45);
    d[2] = i;
    d[3] = below(2) ? 0xff00 | below(16) : below(16);
    *next++ = call(0xdf, 0);
}

int main(void)
{
    static const unsigned char modes[] = {0, 2, 4, 5, 6, 8, 10, 11, 12, 14, 16, 1};
    int i, j;

    call(0x1f, 0);
    image[0] = 24;
    image[1] = 24;
    for (i = 2; i < 4200; i++) {
        image[i] = random() >> 3;
    }
    for (i = 0; i < (int)sizeof(modes); i++) {
        graphics(modes[i], 120);
    }

    d[1] = 16;
    call(0x10, 0);
    call(0x1f, 0);
    image[0] = 24;
    image[1] = 24;
    for (j = 0; j < 20; j++) {
        for (i = 0; i < 16; i++) {
            text_step();
        }
        sum(0xe00000, 0x20000);
    }
    for (i = 0; i < 8; i++) {
        char *screen = (char *)0xe00000 + below(0x10000);

        d[1] = below(30);
        d[2] = below(40);
        d[3] = 127 - d[1];
        pair(0x17, image, screen);                /* _VRAMGET */
        d[1] = below(30);
        d[2] = below(40);
        d[3] = 127 - d[1];
        pair(0x18, image, screen + 0x8000);       /* _VRAMPUT */
    }
    sum((unsigned long)image, 1000);
    sum(0xe00000, 0x20000);
    for (i = 0; i < 12; i++) {
        d[1] = i;
        d[2] = below(512);
        d[3] = below(512);
        *next++ = call(0x1d, 0);                  /* _SCROLL */
        d[1] = i;
        d[2] = d[3] = 0;
        *next++ = call(0x1d, 0);
    }
    d[1] = 0x00088abf;                            /* _FNTGET */
    call(0x19, image);
    sum((unsigned long)image, 9);
    d[1] = 0x41;
    call(0x19, image);
    sum((unsigned long)image, 5);

    W32(0xfe4) = (unsigned long)table;
    W32(0xfe8) = (unsigned long)next - (unsigned long)table;
    W32(0xfe0) = 0x44524157;
    for (;;) {
    }
}
