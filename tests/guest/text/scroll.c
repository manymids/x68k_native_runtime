/* Text VRAM through IPLROM: line feeds past the bottom row, both scroll
   directions, insert, delete, erase, colours, and the CRTC access modes.
   The cursor is off and the program loops at the end, so that the text VRAM
   can be read while nothing changes it. $FE0 gets `TEXT` when it is ready. */
#include <x68k/dos.h>

static void iocs(int function, unsigned long d1, unsigned long d2)
{
    __asm__ volatile("move.l %0,%%d0\n\tmove.l %1,%%d1\n\tmove.l %2,%%d2\n\ttrap #15"
                     : : "m"(function), "m"(d1), "m"(d2)
                     : "d0", "d1", "d2", "a0", "a1", "cc", "memory");
}

static void text(const char *line)
{
    while (*line) {
        iocs(0x20, (unsigned char)*line++, 0);
    }
}

static void numbered(const char *tag, int value)
{
    char line[40];
    int at = 0;

    while (*tag) {
        line[at++] = *tag++;
    }
    line[at++] = '0' + value / 10;
    line[at++] = '0' + value % 10;
    line[at++] = '\r';
    line[at++] = '\n';
    line[at] = 0;
    text(line);
}

#define W16(address) (*(volatile unsigned short *)(address))

int main(void)
{
    int i;

    _dos_super(0);
    iocs(0x1f, 0, 0);                        /* cursor off */
    for (i = 0; i < 45; i++) {
        iocs(0x22, i % 16, 0);               /* _B_COLOR, reverse and bold included */
        numbered("line ", i);
    }
    iocs(0x22, 3, 0);
    iocs(0x23, 4, 0);                        /* top row */
    for (i = 0; i < 3; i++) {
        iocs(0x25, 0, 0);                    /* _B_UP_S scrolls down at the top */
        numbered("above ", i);
        iocs(0x23, 4, 0);
    }
    iocs(0x23, 0, 10);
    iocs(0x2c, 2, 0);                        /* _B_INS */
    text("inserted");
    iocs(0x23, 0, 15);
    iocs(0x2d, 3, 0);                        /* _B_DEL */
    iocs(0x23, 3, 20);
    iocs(0x2b, 0, 0);                        /* _B_ERA_ST to the end of the line */
    iocs(0x23, 3, 22);
    iocs(0x2b, 1, 0);                        /* from the start of the line */
    iocs(0x1f, 0, 0);

    /* CRTC registers directly, below the visible text. */
    W16(0xe8002e) = 0x0ff0;                  /* protected bits */
    W16(0xe8002a) = 0x0353;                  /* planes 0 and 2, masked, together */
    for (i = 0; i < 64; i++) {
        W16(0xe18000 + i * 2) = 0xa5c3 + i * 0x1111;
        *(volatile unsigned char *)(0xe18401 + i * 2) = 0x5a + i;
    }
    W16(0xe8002a) = 0x0233;                  /* masked, one plane */
    for (i = 0; i < 64; i++) {
        W16(0xe38800 + i * 2) = 0xffff;
    }
    W16(0xe8002a) = 0x0005;                  /* raster copy on planes 0 and 2 */
    W16(0xe8002c) = 0xc0d0;
    W16(0xe80480) = 8;
    W16(0xe8002c) = 0xc2d1;                  /* copies again while it is on */
    W16(0xe80480) = 0;
    W16(0xe8002c) = 0xc0d2;                  /* off: must not copy */
    W16(0xe8002a) = 0x0033;
    *(volatile unsigned long *)0xfe0 = 0x54455854;
    for (;;) {
    }
}
