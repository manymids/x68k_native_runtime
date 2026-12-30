/* _CRTMOD, the palette calls, _CONTRAST, _HSVTORGB and _B_CONSOL through the
   IOCS. Results and the machine state after each call go to a table. $FE4
   holds its address and $FE8 its length, and $FE0 gets `MODE` at the end. */
#include <x68k/dos.h>

#define W16(address) (*(volatile unsigned short *)(address))
#define W8(address) (*(volatile unsigned char *)(address))
#define W32(address) (*(volatile unsigned long *)(address))

static unsigned short table[0x8000]; /* about 12,000 words are used */
static unsigned short *next = table;

static unsigned long iocs(int function, unsigned long d1, unsigned long d2)
{
    unsigned long result;

    __asm__ volatile("move.l %1,%%d0\n\tmove.l %2,%%d1\n\tmove.l %3,%%d2\n\ttrap #15\n\t"
                     "move.l %%d0,%0"
                     : "=m"(result)
                     : "m"(function), "m"(d1), "m"(d2)
                     : "d0", "d1", "d2", "a0", "a1", "cc", "memory");
    return result;
}

static void keep(unsigned long value)
{
    *next++ = value >> 16;
    *next++ = value;
}

static void range(unsigned long from, int words)
{
    while (words-- > 0) {
        *next++ = W16(from);
        from += 2;
    }
}

/* IOCS work that does not name a driver, then the video registers. */
static void state(void)
{
    range(0x93c, 1);          /* mode, pages */
    range(0x942, 5);          /* planes, text and console addresses */
    range(0x960, 12);         /* graphic window, limits, position */
    range(0x994, 1);          /* colour */
    range(0xe80028, 2);
    range(0xe82400, 1);
    range(0xe82500, 1);
    range(0xe82600, 1);
    *next++ = W8(0xe8e001) & 15;
    range(0xe82000, 256);
    range(0xe82200, 16);
    range(0xeb0808, 5);
}

/* Text in the new size, so that the screen depends on the limits. */
static void sample(long words)
{
    const unsigned long *at = (const unsigned long *)0xe00000;
    unsigned long total = 0;
    long i;

    for (i = 0; i < 150; i++) {
        iocs(0x20, 0x21 + i % 94, 0);
    }
    iocs(0x1f, 0, 0);
    for (i = 0; i < words; i++) {
        total = (total << 5) + total + *at++;
    }
    keep(total);
}

int main(void)
{
    static const unsigned char again[] = {16, 4, 0, 12, 18, 16};
    static const unsigned short hue[][3] = {
        {0, 0, 0}, {0, 31, 31}, {32, 31, 31}, {64, 20, 25}, {100, 31, 16},
        {128, 7, 31}, {191, 31, 31}, {192, 31, 31}, {10, 32, 0}, {10, 0, 31},
    };
    int i;

    iocs(0x1f, 0, 0);
    for (i = 0; i < 20; i++) {
        keep(iocs(0x10, i, 0));
        keep(iocs(0x10, 0xffff, 0));
        iocs(0x1f, 0, 0);
        state();
        sample(0x1000);
    }
    for (i = 0; i < (int)sizeof(again); i++) {
        W16(0xe82600) = i & 1 ? 0x2f : 0x20;     /* with graphics shown, too */
        keep(iocs(0x10, 0x100 + again[i], 0));   /* without the clear */
        iocs(0x1f, 0, 0);
        state();
        sample(0x1000);
    }
    iocs(0x10, 16, 0);
    iocs(0x1f, 0, 0);
    for (i = 0; i < 18; i++) {
        keep(iocs(0x11, i, 0));                  /* _CONTRAST */
        *next++ = W8(0xe8e001) & 15;
    }
    iocs(0x11, 0xfffe, 0);
    *next++ = W8(0xe8e001) & 15;
    keep(iocs(0x11, 0xffff, 0));
    keep(iocs(0x10, 0x113, 0));                  /* unknown modes */
    keep(iocs(0x10, 0x55, 0));
    for (i = 0; i < 10; i++) {
        keep(iocs(0x12, ((unsigned long)hue[i][0] << 16) | (hue[i][1] << 8) | hue[i][2], 0));
    }
    for (i = 0; i < 1500; i++) {                 /* a walk through the HSV solid */
        keep(iocs(0x12, ((unsigned long)(i * 7 % 200) << 16) | (i * 11 % 32) << 8 | i * 5 % 32, 0));
    }
    for (i = 0; i < 18; i++) {
        keep(iocs(0x13, i, 0xffffffffUL));       /* _TPALET: query */
        keep(iocs(0x13, i, 0x1111UL * i + 1));
        keep(iocs(0x13, i, 0xffffffffUL));
        range(0xe82200, 16);
    }
    for (i = 0; i < 18; i++) {
        keep(iocs(0x14, i, 0x0842UL * i));       /* _TPALET2 */
        range(0xe82200, 16);
    }
    for (i = 0; i < 16; i++) {
        keep(iocs(0x13, i, 0xfffffffeUL));       /* back to the start-up value */
    }
    range(0xe82200, 16);
    for (i = 0; i < 17; i++) {
        keep(iocs(0x15, i, 0));                  /* _TCOLOR */
        range(0xe8002a, 1);
    }
    iocs(0x15, 3, 0);
    keep(iocs(0x2e, 0x00080010, 0x002f0007));    /* _B_CONSOL */
    iocs(0x1f, 0, 0);
    state();
    keep(iocs(0x2e, 0xffffffffUL, 0xffffffffUL));
    keep(iocs(0x2e, 0, 0x005f001e));
    iocs(0x1f, 0, 0);
    state();

    iocs(0x10, 16, 0);
    sample(0x20000);                             /* all four planes */

    W32(0xfe4) = (unsigned long)table;
    W32(0xfe8) = (unsigned long)next - (unsigned long)table;
    W32(0xfe0) = 0x4d4f4445;
    for (;;) {
    }
}
