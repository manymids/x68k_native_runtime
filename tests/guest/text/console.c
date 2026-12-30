/* The IOCS text screen under a long mixed stream, then Human68k's _PRINT.
   The same file runs on M0 and on M3. After each step it stores the position,
   and now and then a sum of the visible text VRAM. $FE4 holds the address of
   the table, $FE8 its length, and $FE0 gets `CONS` at the end.

   `PLAIN` leaves out JIS codes and the narrow two-byte characters ($80xx,
   $F0xx-$F3xx). The ROM moves one column for them, and IOCS.X moves two.

   User characters and the bell are left out: they depend on a driver. */
#include <x68k/dos.h>

#define W32(address) (*(volatile unsigned long *)(address))
#define CHECKS 24

struct regs {
    unsigned long d0, d1, d2, d3, d4, a1;
};

static unsigned long table[16000];
static unsigned long *next = table;
static unsigned long seed = 0x1234567;
static struct regs r;

static void iocs(void)
{
    __asm__ volatile("lea %0,%%a2\n\tmovem.l (%%a2),%%d0-%%d4\n\tmove.l 20(%%a2),%%a1\n\t"
                     "trap #15\n\t"
                     "movem.l %%d0-%%d4,(%%a2)\n\tmove.l %%a1,20(%%a2)"
                     : "+m"(r)
                     :
                     : "d0", "d1", "d2", "d3", "d4", "a0", "a1", "a2", "cc", "memory");
}

static unsigned long call(int function, unsigned long d1, unsigned long d2)
{
    r.d0 = function;
    r.d1 = d1;
    r.d2 = d2;
    iocs();
    return r.d0;
}

static unsigned long random(void)
{
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    return seed;
}

static unsigned int below(unsigned int limit)
{
    return (unsigned int)((random() >> 8) & 0x7fff) % limit;
}

static void put(unsigned int code)
{
    *next++ = call(0x20, code, 0);
}

static void string(const char *text)
{
    while (*text) {
        put((unsigned char)*text++);
    }
}

static void decimal(unsigned int value)
{
    if (value >= 10) {
        decimal(value / 10);
    }
    put('0' + value % 10);
}

/* Lead bytes whose shapes are all in the CGROM. */
static unsigned int kanji(void)
{
    static const unsigned char lead[] = {0x81, 0x82, 0x83, 0x84, 0x88, 0x89, 0x90, 0x97,
                                         0x98, 0x9f, 0xe0, 0xe5, 0xea, 0x81, 0x82, 0x83};
    unsigned int low = 0x40 + below(0xbd);

    return (lead[below(16)] << 8) | low;
}

static void sum(void)
{
    const unsigned long *at;
    unsigned long total = 0;
    int plane, i;

    call(0x1f, 0, 0);
    for (plane = 0; plane < 4; plane++) {
        at = (const unsigned long *)(0xe00000 + plane * 0x20000UL);
        for (i = 0; i < 496 * 32; i++) {
            total = (total << 5) + total + *at++;   /* order matters */
        }
    }
    *next++ = total;
}

static void sequence(void)
{
    static const char finals[] = "ABCDJKLMmmmmmsuHz";
    int count = below(4), i;

    put(27);
    switch (below(12)) {
    case 0:
        put('D');
        return;
    case 1:
        put('M');
        return;
    case 2:
        put('E');
        return;
    case 3:
        put('=');
        put(32 + below(40));
        put(32 + below(110));
        return;
    case 4:
        put('[');
        decimal(below(34));
        put(';');
        decimal(below(100));
        put(below(2) ? 'H' : 'f');
        return;
    case 5:
        put(below(8) ? 'q' : '*');
        return;
    case 6:
        call(0x1f, 0, 0);
        string("[>5");
        put(below(3) ? 'l' : 'h');
        return;
    }
    put('[');
    for (i = 0; i < count; i++) {
        if (i) {
            put(';');
        }
        switch (below(4)) {
        case 0:
            decimal(below(4));
            break;
        case 1:
            decimal(30 + below(20));
            break;
        case 2:
            decimal(below(12));
            break;
        }
    }
    put(finals[below(17)]);
}

static void step(void)
{
    static const unsigned char controls[] = {8, 9, 10, 11, 12, 13, 10, 13, 26, 30, 1, 10};
    static const char message[] = "put \x83\x65\x83\x58\x83\x67 \xb1\xb2\xfe|\\~";
    unsigned int code;
    int i;

    switch (below(20)) {
    case 0:
    case 1:
    case 2:
    case 3:
        for (i = below(30); i >= 0; i--) {
            put(0x20 + below(0x5f));
        }
        break;
    case 4:
    case 5:
        for (i = below(20); i >= 0; i--) {
            code = kanji();
            put(code >> 8);
            put(code & 0xff);
        }
        break;
    case 6:
        put(kanji());                              /* both bytes in one call */
        break;
#ifndef PLAIN
    case 7:
        put(0x2121 + below(94) + (below(8) << 8)); /* JIS */
        break;
    case 8:
        put(0xa0 + below(0x40));
        put(0x80);
        put(0x20 + below(0xd0));
        break;
    case 9:
        put(0xf0 + below(4));
        put(0x20 + below(0xd0));
        break;
#endif
    case 10:
    case 11:
        code = controls[below(12)];
        put(code == 26 && below(4) ? 10 : code);
        break;
    case 12:
    case 13:
    case 14:
        sequence();
        break;
    case 15:
        *next++ = call(0x22, below(17), 0);
        break;
    case 16:
        *next++ = call(0x23, below(100), below(33));
        break;
    case 17:
        *next++ = call(0x24 + below(6), below(5), 0);
        break;
    case 18:
        *next++ = call(0x2a + below(4), below(4), 0);
        break;
    case 19:
        r.d1 = below(16);
        r.d2 = below(130);
        r.d3 = below(31);
        r.d4 = below(24);
        r.a1 = (unsigned long)message + below(14);
        r.d0 = 0x2f;
        iocs();
        *next++ = r.d0;
        *next++ = r.d2;
        *next++ = r.d4;
        *next++ = r.a1 - (unsigned long)message;
        break;
    }
    *next++ = call(0x23, 0xffff, 0);
}

int main(void)
{
    int i, j;

    /* A console inside the screen, then the one programs normally have. The
       ROM clears with long words, so its left edge must be an even column. */
    call(0x1f, 0, 0);
    *next++ = call(0x2e, 0, 0x005f001e);
    call(0x22, 3, 0);
    put(27);
    string("[s");
    call(0x2a, 2, 0);
    sum();
    *next++ = call(0x2e, 0x00100010, 0x002f0007);
    *next++ = r.d1;
    *next++ = r.d2;
    for (i = 0; i < 120; i++) {
        step();
    }
    call(0x22, 3, 0);
    sum();
    *next++ = call(0x2e, 0xffffffffUL, 0xffffffffUL);
    *next++ = r.d1;
    *next++ = r.d2;
    call(0x2e, 0, 0x005f001e);
    for (j = 0; j < CHECKS; j++) {
        for (i = 0; i < 40; i++) {
            step();
        }
        sum();
    }

    /* Human68k's console driver on M0, the DOS service on M3. */
    put(0);
    put(0);
    put(27);
    string("[>5l");
    put(27);
    string("[m");
    call(0x2a, 2, 0);
    *next++ = 0x444f5300;
    _dos_print("plain text\r\nsecond\tline\tback\b\b!\r\n");
    sum();
    _dos_print("\x1b[31mcolour \x1b[7mreversed\x1b[m \x83\x65\x83\x58\x83\x67\xb1\xb2\xb3\r\n");
    sum();
    for (i = 0; i < 20; i++) {
        _dos_print("a line that is long enough to pass the last column of the screen and go on, ");
    }
    sum();
    _dos_print("\r\n\x1b[5;10Hplaced\x1b[2K\x1b[10;1H\x1b[0J");
    sum();
    for (i = 0; i < 40; i++) {
        _dos_print("scroll\r\n");
    }
    _dos_putchar('Q');
    sum();
    *next++ = call(0x23, 0xffff, 0);

    call(0x1f, 0, 0);
    W32(0xfe4) = (unsigned long)table;
    W32(0xfe8) = (unsigned long)next - (unsigned long)table;
    W32(0xfe0) = 0x434f4e53;
    for (;;) {
    }
}
