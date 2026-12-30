/* _CLIPPUT: which dots of a line it sets and clears, for every place of a small
 * picture between the edges, and for edges outside the screen. A bottom above
 * the top is not here: M0 does not come back from it. */
#define MARKER 0x434C4950 /* CLIP */
#define TABLE 40000
#include "../exec/common.h"
#define B(at) (*(volatile unsigned char *)(at))
#define L(at) (*(volatile unsigned long *)(at))
static unsigned char pic[4 + 8] __attribute__((aligned(2)));
static short clip[4];
static void clipput(long d1, long d2)
{
    register long r0 __asm__("d0") = 0x1C; register long r1 __asm__("d1") = d1; register long r2 __asm__("d2") = d2;
    register void *p1 __asm__("a1") = pic; register void *p2 __asm__("a2") = clip;
    __asm__ volatile("trap #15" : "+d"(r0), "+d"(r1), "+d"(r2), "+a"(p1), "+a"(p2) : : "d3", "a0", "cc", "memory");
}
static unsigned long dots2(int x, int y)
{
    unsigned long a, b;
    *(long *)(pic + 4) = -1; L(0xE00000 + y * 128) = 0; clipput(x, y); a = L(0xE00000 + y * 128);
    *(long *)(pic + 4) = 0; L(0xE00000 + y * 128) = -1; clipput(x, y); b = ~L(0xE00000 + y * 128);
    return (a & 0xFFFF0000UL) | b >> 16;
}
int main(void)
{
    static const short out[][4] = {{-5,0,900,900},{-1,0,900,900},{0,-1,900,900},{0,-5,900,900},{0,0,1023,900},{0,0,1024,900},{0,0,1025,900},{0,0,2000,900},{0,0,900,1023},{0,0,900,1024},{0,0,900,1025},{0,0,900,2000},{-5,-5,1024,1024},{-1,299,1,301},{3,0,3,900},{5,0,3,900},{0,300,900,300},{0,301,900,300},{0,0,-1,900},{0,0,900,-1}};
    int x, w, l, r, i, k;
    W32(0xFE4) = (unsigned long)table; W32(0xFE8) = sizeof table;
    *(short *)(pic + 2) = 1; clip[1] = 0; clip[3] = 900;
    for (x = 0; x < 9; x++) for (w = 1; w < 11; w++) for (l = 0; l < w && l < 7; l++) for (r = l + 1; r < 16 - x && r < 14; r++) {
        *(short *)pic = w; clip[0] = x + l; clip[2] = x + r;
        note(0x53000000UL | x << 16 | w << 8 | l << 4 | r); note(dots2(x, 300));
    }
    for (i = 0; i < 20; i++) for (x = -4; x < 12; x += 5) for (k = 299; k < 302; k++) { for (l = 0; l < 4; l++) clip[l] = out[i][l]; *(short *)pic = 9; note(0x54000000UL | i << 16 | (x & 255) << 8 | (k - 299)); note(dots2(x, k)); }
    { static const short xs[] = {-9,-7,-4,-2,-1,1,3,1015,1019,1023}, ls[] = {-3,-1,0,2,1017,1021,1023}, rs[] = {-2,-1,0,1,4,6,8,1018,1022,1023,1024,1026}; int m;
      *(short *)(pic + 2) = 1;
      clip[1] = 0; clip[3] = 900;
      for (i = 0; i < 10; i++) for (k = 0; k < 7; k++) for (m = 0; m < 12; m++) for (w = 2; w < 13; w += 3) {
        unsigned long at = 0xE00000 + 300 * 128 + (xs[i] > 900 ? 124 : 0), p, q;
        *(short *)pic = w; clip[0] = ls[k]; clip[2] = rs[m];
        L(at) = 0; L(at + (xs[i] > 900 ? -124 : 124)) = 0; *(long *)(pic + 4) = -1; clipput(xs[i], 300); p = L(at); q = L(at + (xs[i] > 900 ? 4 : -4));
        note(0x55000000UL | i << 12 | k << 8 | m << 4 | w); note(p); L(at) = 0; L(at + (xs[i] > 900 ? 4 : -4)) = q;
        *(long *)(pic + 4) = 0; L(at) = -1; clipput(xs[i], 300); note(L(at)); L(at) = 0;
      }
    }
    {  int n;
      static const short hs[][3] = {{-2, 0, 1}, {-1, 0, 900}, {-2, -1, 900}, {-2, -5, 900}, {-1, -1, 1}, {3, -1, 900}, {3, 0, 3}, {1022, 0, 1024}, {1022, 1023, 1026}, {1023, 0, 1023}};
      *(short *)pic = 9; *(short *)(pic + 2) = 3;
      { static unsigned char tall[4 + 6] = {0, 9, 0, 3, 0xFF, 0x80, 0xAA, 0, 0x55, 0x80}; for (i = 0; i < 10; i++) pic[i] = tall[i]; }
      clip[0] = 0; clip[2] = 900;
      for (i = 0; i < 10; i++) { unsigned long at = 0xE00000 + (hs[i][0] > 900 ? 1020 * 128UL : 0); clip[1] = hs[i][1]; clip[3] = hs[i][2];
        for (n = 0; n < 6; n++) { L(at + n * 128) = 0; }
        clipput(2, hs[i][0]); note(0x56000000UL | i); for (n = 0; n < 6 - (hs[i][0] > 900 ? 2 : 0); n++) note(L(at + n * 128)); }
    }
    finish(); return 0;
}
