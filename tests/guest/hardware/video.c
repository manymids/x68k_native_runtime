/* The IOCS calls $91 to $93: the registers of the video controller. */
#define MARKER 0x56494445 /* VIDE */
#define TABLE 4000
#include "../exec/common.h"
#define W(at) (*(volatile unsigned short *)(at))

static unsigned long r[5]; /* D0 D1 D2 A1 A2 */
static void iocs(int number, unsigned long d1)
{
    r[0] = 0xABCDEF00 | number; r[1] = d1; r[2] = 0x12345678; r[3] = 0x111; r[4] = 0x222;
    __asm__ volatile("movem.l (%0),%%d0-%%d2/%%a1-%%a2\n\tmove.l %0,-(%%sp)\n\ttrap #15\n\tmove.l (%%sp)+,%0\n\t"
                     "movem.l %%d0-%%d2/%%a1-%%a2,(%0)"
                     : : "a"(r) : "d0", "d1", "d2", "a1", "a2", "cc", "memory");
}

int main(void)
{
    static const unsigned long values[] = {0xFFFFFFFF, 0x12E4, 0xFFFF, 0, 0x10006, 0xFFFF1234, 0xFFFFFFFF, 3, 0x3F7F, 0x80000000, 0x12E4, 0xFFFFFFFE};
    int number, i, k, mode;

    for (mode = 0; mode < 2; mode++) {
        r[0] = 0;
        iocs(0x10, mode ? 12 : 16);
        for (number = 0x91; number < 0x94; number++) {
            note(0x53540000 | mode << 8 | number);
            note(W(0xE82400)); note(W(0xE82500)); note(W(0xE82600));
            for (i = 0; i < 12; i++) {
                iocs(number, values[i]);
                for (k = 0; k < 5; k++) note(r[k]);
                note(W(0xE82400)); note(W(0xE82500)); note(W(0xE82600)); note(W(0xE80028));
            }
        }
    }
    /* which bits of the CRTC's R20 the first one keeps */
    note(0x53540200);
    for (i = 0; i < 6; i++) {
        static const unsigned short modes[] = {0x0016, 0x0316, 0x0F16, 0x1016, 0x1B16, 0x0816};

        for (k = 0; k < 3; k++) {
            W(0xE80028) = modes[i];
            iocs(0x91, k == 0 ? 0xFFFFFFFF : k == 1 ? 1 : 0xFFF6);
            note(r[0]); note(W(0xE82400)); note(W(0xE80028));
        }
    }
    iocs(0x10, 16);
    finish();
    return 0;
}
