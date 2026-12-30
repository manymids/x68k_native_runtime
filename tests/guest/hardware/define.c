/* `_DEFCHR`, the characters a program makes itself: which codes it takes, what
   it returns, and what `_FNTADR` and `_FNTGET` give afterwards. */
#define MARKER 0x44454643 /* DEFC */
#define TABLE 4000
#include "../exec/common.h"

static unsigned long r[4]; /* D0 D1 D2 A1 */
static unsigned char shape[80] __attribute__((aligned(4))), got[80] __attribute__((aligned(4)));

static void iocs(int number, unsigned long d1, unsigned long d2, const void *a1)
{
    r[0] = number; r[1] = d1; r[2] = d2; r[3] = (unsigned long)a1;
    __asm__ volatile("movem.l (%0),%%d0-%%d2/%%a1\n\tmove.l %0,-(%%sp)\n\ttrap #15\n\t"
                     "move.l (%%sp)+,%0\n\tmovem.l %%d0-%%d2/%%a1,(%0)"
                     : : "a"(r) : "d0", "d1", "d2", "a1", "a2", "cc", "memory");
}

int main(void)
{
    static const unsigned short codes[] = {
        0x7621, 0x7670, 0x7675, 0x767E, 0x7720, 0x7721, 0x777E, 0x777F, 0x7821, 0x7521, 0x7620, 0x767F,
        0xEB9F, 0xEBFC, 0xEC40, 0xEC9E, 0xEC9F, 0xF400, 0xF441, 0xF4FF, 0xF500, 0xF5FF, 0xF600, 0xF300,
        0xF3FF, 0x0041, 0x00FF, 0x0100, 0x2121, 0x3021, 0x8140, 0x889F, 0xFFFF, 0x0000};
    static const unsigned short sizes[] = {8, 12, 6, 0, 16};
    int i, k, n;

    note(0x53540001);
    for (k = 0; k < 5; k++)
        for (i = 0; i < 34; i++) {
            unsigned long sum = 0, at, made;

            for (n = 0; n < 80; n++) { shape[n] = n * 13 + i * 5 + k * 3 + 1; got[n] = 0; }
            iocs(0x0F, (unsigned long)sizes[k] << 16 | codes[i], 0x1234, shape);
            made = r[0];
            note(r[0]); note(r[1]); note(r[2]); note(r[3] - (unsigned long)shape);
            /* the 6 x 12 font of the ROM is not in the CGROM: M3 makes one. _FNTADR
               takes 0 as 8 with IOCS.X, as M3 does, and as 12 without */
            if (k > 2 || (sizes[k] == 6 && codes[i] < 0x200)) continue;
            iocs(0x16, codes[i], sizes[k], 0);
            /* D0 to D2, the address only where the ROM is */
            at = r[0]; note(at >= 0xF00000 ? 1 : 0); note(r[1]); note(r[2]);
            /* the others look as the font does, and so does $F3xx, where
               nothing is stored though the answer is 0 */
            if (at >= 0xF00000 || made != 0 || codes[i] >> 8 == 0xF3) continue;
            iocs(0x19, (unsigned long)sizes[k] << 16 | codes[i], 0, got);
            for (n = 0; n < 80; n++) sum = (sum << 5 | sum >> 27) ^ got[n];
            note(sum);
        }
    finish();
    return 0;
}
