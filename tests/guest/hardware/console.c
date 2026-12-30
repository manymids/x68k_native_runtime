/* Text by IOCS while the CRTC joins planes or keeps bits, as a program that
 * draws by itself may leave it. */
#define MARKER 0x434F4E53 /* CONS */
#define TABLE 30000
#include "../exec/common.h"

#define W(a) (*(volatile unsigned short *)(a))
#define L(a) (*(volatile unsigned long *)(a))

static void iocs(int number, long d1, long d2, long d3, void *a1)
{
    register long r0 __asm__("d0") = number, r1 __asm__("d1") = d1, r2 __asm__("d2") = d2, r3 __asm__("d3") = d3;
    register void *p __asm__("a1") = a1;
    __asm__ volatile("trap #15" : "+d"(r0), "+d"(r1), "+d"(r2), "+d"(r3), "+a"(p) : : "d4", "d5", "a0", "a2", "cc", "memory");
}

int main(void)
{
    static const unsigned short modes[] = {0x000, 0x033, 0x130, 0x1C0, 0x200, 0x2F3, 0x3F0, 0x380};
    static const char *const words[] = {"A", "\x8a\xbf", "\x1b[K", "\x1b[1K", "\x1b[2K", "\r\n", "\x1b[L", "\x1b[M", "\x1b[7mB\x1b[m", "\x1b[J", "\x1b[1;5HC"};
    static const unsigned char colours[] = {1, 9, 10, 11, 8, 3};
    int m, k, c, plane, y, x;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    iocs(0x81, 0, 0, 0, 0);
    iocs(0x10, 16, 0, 0, 0);
    iocs(0xAF, 0, 0, 0, 0); /* no cursor */
    for (m = 0; m < 8; m++) for (k = 0; k < 11; k++) for (c = 0; c < (k < 5 ? 6 : 2); c++) {
        note(0x53540000 + (m << 12) + (k << 8) + c);
        W(0xE8002A) = 0;
        for (plane = 0; plane < 4; plane++) for (y = 0; y < 64; y++) for (x = 0; x < 16; x += 4)
            L(0xE00000 + plane * 0x20000UL + (y + (k > 8 ? 448 : 0)) * 128 + x) = (0x9E3779B9UL >> (plane + y % 7)) ^ x * 0x01020408UL;
        iocs(0x15, colours[c], 0, 0, 0);
        iocs(0x23, 3, k > 8 ? 29 : 1, 0, 0);
        W(0xE8002E) = 0x0FF0 + c;
        W(0xE8002A) = modes[m];
        iocs(0x21, 0, 0, 0, (void *)words[k]);
        note(L(0xE80028));
        W(0xE8002A) = 0;
        for (plane = 0; plane < 4; plane++) {
            unsigned long sum = 0;
            for (y = 0; y < 64; y++) for (x = 0; x < 16; x += 4) sum = (sum << 7 | sum >> 25) ^ L(0xE00000 + plane * 0x20000UL + (y + (k > 8 ? 448 : 0)) * 128 + x);
            note(sum);
        }
    }
    finish();
    return 0;
}
