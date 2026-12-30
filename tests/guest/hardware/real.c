/* The $FE calls of FLOAT2.X that games make: the random numbers, sine and
   cosine, and the calls that take their arguments on the stack. */
#define MARKER 0x5245414C /* REAL */
#define TABLE 8000
#include "../exec/common.h"

static unsigned long r[7]; /* D0 to D3, CCR; for PUSHED the stack, CCR, D0, D1 */

#define CALL(name, word) \
__attribute__((noinline)) static void name(void) \
{ \
    __asm__ volatile("movem.l (%0),%%d0-%%d3\n\tmove.l %0,-(%%sp)\n\tmove.w #0,%%ccr\n\t.dc.w " word "\n\t" \
                     "move.w %%sr,%%d4\n\tmove.l (%%sp)+,%0\n\tandi.l #31,%%d4\n\tmovem.l %%d0-%%d4,(%0)" \
                     : : "a"(r) : "d0", "d1", "d2", "d3", "d4", "cc", "memory"); \
}
/* The same with the four values pushed as the arguments. The results come back there. */
#define PUSHED(name, word) \
__attribute__((noinline)) static void name(void) \
{ \
    __asm__ volatile("movem.l (%0),%%d0-%%d3\n\tmove.l %0,-(%%sp)\n\tmovem.l %%d0-%%d3,-(%%sp)\n\t" \
                     "move.l #0x11111111,%%d0\n\tmove.l #0x22222222,%%d1\n\tmove.w #0,%%ccr\n\t.dc.w " word "\n\t" \
                     "move.w %%sr,%%d4\n\tmove.l %%d0,%%d5\n\tmove.l %%d1,%%d6\n\tmovem.l (%%sp)+,%%d0-%%d3\n\tmove.l (%%sp)+,%0\n\t" \
                     "andi.l #31,%%d4\n\tmovem.l %%d0-%%d6,(%0)" \
                     : : "a"(r) : "d0", "d1", "d2", "d3", "d4", "d5", "d6", "cc", "memory"); \
}
CALL(seed, "0xFE0D") CALL(any, "0xFE0E")
CALL(sine, "0xFE36") CALL(cosine, "0xFE37") CALL(to_real, "0xFE1A")
CALL(plus, "0xFE2B") CALL(times, "0xFE2D") CALL(over, "0xFE2E")
PUSHED(c0, "0xFEE0") PUSHED(c1, "0xFEE1") PUSHED(c2, "0xFEE2") PUSHED(c3, "0xFEE3")
PUSHED(c4, "0xFEE4") PUSHED(c5, "0xFEE5") PUSHED(c6, "0xFEE6") PUSHED(c7, "0xFEE7")
PUSHED(c8, "0xFEE8") PUSHED(c9, "0xFEE9") PUSHED(ca, "0xFEEA") PUSHED(cb, "0xFEEB")
PUSHED(cc, "0xFEEC") PUSHED(cd, "0xFEED") PUSHED(ce, "0xFEEE") PUSHED(cf, "0xFEEF")
PUSHED(d0, "0xFEF0")
static void (*const pushed[])(void) = {c0, c1, c2, c3, c4, c5, c6, c7, c8, c9, ca, cb, cc, cd, ce, cf, d0};

static void set(unsigned long a, unsigned long b, unsigned long c, unsigned long d)
{
    r[0] = a; r[1] = b; r[2] = c; r[3] = d;
}
static void all(void) { int i; for (i = 0; i < 5; i++) note(r[i]); }
static void pile(void) { int i; for (i = 0; i < 7; i++) note(r[i]); }

int main(void)
{
    static const unsigned long seeds[] = {0, 1, 2, 3, 100, 12345, 32767, 32768, 65535, 65536, 0xFFFFFFFF, 0x12345678};
    static const unsigned long reals[][2] = {
        {0, 0}, {0x80000000, 0}, {0x3FF00000, 0}, {0xBFF00000, 0}, {0x3FE00000, 0}, {0x400921FB, 0x54442D18},
        {0x3FF921FB, 0x54442D18}, {0x401921FB, 0x54442D18}, {0xC0590000, 0}, {0x40F86A00, 0x12345678},
        {0x3E112E0B, 0xE826D695}, {0x7FEFFFFF, 0xFFFFFFFF}, {0x00100000, 0}, {0x3FD55555, 0x55555555}};
    int i, k;

    note(0x53540001);
    for (i = 0; i < 6; i++) { set(1, 2, 3, 4); any(); all(); }
    note(0x53540002);
    for (i = 0; i < 12; i++) {
        set(seeds[i], 2, 3, 4); seed(); r[4] &= 15; all();
        for (k = 0; k < 8; k++) { set(7, 8, 9, 10); any(); note(r[0]); }
    }
    set(1, 0, 0, 0); seed();
    for (i = 0; i < 300; i++) { any(); note(r[0]); }
    note(0x53540003);
    /* M3 rounds right, and FLOAT2.X has an error of a bit or two at the end */
    for (i = 0; i < 14; i++) {
        if (i == 7 || i == 11) continue;
        set(reals[i][0], reals[i][1], 3, 4); sine(); r[1] >>= 16; all();
        set(reals[i][0], reals[i][1], 3, 4); cosine(); r[1] >>= 16; all();
    }
    note(0x53540004);
    /* the angles of a table: i * pi / 128, and i * pi * 2 / 256 the other way */
    for (i = 0; i < 256; i++) {
        unsigned long a, b;

        set(i, 0, 0, 0); to_real();
        r[2] = 0x400921FB; r[3] = 0x54442D18; times();
        r[2] = 0x40600000; r[3] = 0; over();
        a = r[0]; b = r[1];
        note(a); note(b);
        for (k = 0; k < 2; k++) {
            set(a, b, 3, 4);
            if (k) cosine(); else sine();
            r[2] = 0x40000000; r[3] = 0; plus();
            if (i != 192) { note(r[0]); note(r[1] >> 16); }
        }
    }
    note(0x53540005);
    for (i = 0; i < 17; i++) {
        static const unsigned long whole[][2] = {
            {7, 3}, {0xFFFFFFF9, 3}, {7, 0xFFFFFFFD}, {100000, 100000}, {0x80000000, 0xFFFFFFFF}, {5, 0}, {0, 5}};

        if (i < 7 || i == 8)
            for (k = 0; k < 7; k++) { set(whole[k][0], whole[k][1], 3, 4); pushed[i](); pile(); }
        else
            for (k = 0; k < 14; k++) {
                const unsigned long *b = reals[(k * 5 + 2) % 14];

                if (i == 9 || i == 10) set(0x3FC00000 + k * 0x00812345, 1, 2, 3);
                else set(reals[k][0], reals[k][1], b[0], b[1]);
                pushed[i](); pile();
            }
    }
    finish();
    return 0;
}
