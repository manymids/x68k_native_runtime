/* The drawing calls of the text screen while the CRTC writes to another plane
 * than the one of the address: what comes to plane 3 is every byte a call
 * writes, those that it does not change too. */
#define MARKER 0x4A4F494E /* JOIN */
#define TABLE 30000
#include "../exec/common.h"

#define W(a) (*(volatile unsigned short *)(a))
#define L(a) (*(volatile unsigned long *)(a))
#define PLANE(n) (0xE00000UL + (n) * 0x20000UL)

static unsigned short picture[2 + 200], clip[4] = {70, 0, 97, 200}, block[6];

static void iocs(int number, long d1, long d2, void *a1, void *a2)
{
    register long r0 __asm__("d0") = number, r1 __asm__("d1") = d1, r2 __asm__("d2") = d2;
    register void *p __asm__("a1") = a1, *q __asm__("a2") = a2;
    __asm__ volatile("trap #15" : "+d"(r0), "+d"(r1), "+d"(r2), "+a"(p), "+a"(q) : : "d3", "d4", "d5", "a0", "cc", "memory");
}

/* Lines 100 to 103, dots 32 to 159. */
static void fresh(void)
{
    int y, x;
    W(0xE8002A) = 0;
    for (y = 99; y < 105; y++) for (x = 0; x < 24; x += 4) { L(PLANE(0) + y * 128 + x) = 0x11223344 + (y * 0x01010101) + x * 0x04030201; L(PLANE(3) + y * 128 + x) = 0; }
}

static void seen(void)
{
    int y, x;
    W(0xE8002A) = 0;
    for (y = 99; y < 105; y++) for (x = 4; x < 20; x += 4) note(L(PLANE(3) + y * 128 + x));
}

int main(void)
{
    static const unsigned char widths[] = {1, 5, 8, 9, 15, 16, 17, 23, 24, 25, 32, 33, 40};
    int i, k, shift;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    for (i = 0; i < 200; i++) picture[2 + i] = 0xA5C3 + i * 0x1357;
    picture[1] = 3;
    dos(0x20, (unsigned long[]){0}, 4);
    for (k = 0; k < 2; k++) for (i = 0; i < (int)sizeof widths; i++) for (shift = 0; shift < 8; shift++) {
        note(0x53540000 + k * 0x1000 + widths[i] * 16 + shift); picture[0] = widths[i];
        fresh(); W(0xE8002A) = 0x180;
        iocs(k ? 0x1C : 0x1B, 64 + shift, 100, picture, clip); seen();
    }
    for (k = 0xD3; k < 0xD9; k++) if (k != 0xD5) for (i = 0; i < (int)sizeof widths; i++) for (shift = 0; shift < 8; shift += 3) {
        note(0x54540000 + (k << 12) + widths[i] * 16 + shift);
        block[0] = 0; block[1] = 64 + shift; block[2] = 100; block[3] = k == 0xD4 ? 3 : widths[i]; block[4] = k < 0xD6 ? 0xA5C3 : k == 0xD8 ? 3 : 3; block[5] = 0x5AC3;
        fresh(); W(0xE8002A) = 0x180;
        iocs(k, 0, 0, block, 0); seen();
    }
    finish();
    return 0;
}
