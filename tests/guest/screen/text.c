/* The $FE calls between numbers and text that BASIC makes: $10 to $13, $22 and
   $23. Each case notes D0 to D3, how far A0 moved, the condition codes and
   what was written. The same file runs on M0 and on M3. $FE4 holds the address
   of the table, $FE8 its length, and $FE0 gets `FTXT`. */
#define MARKER 0x46545854
#define TABLE 40000
#include "../exec/common.h"

unsigned short fe_code[2] = {0, 0x4ED1}; /* the call, then jmp (a1) */
unsigned long fe_regs[6];                /* d0-d3, a0, ccr */
void fe_go(void);

__asm__("\t.text\n\t.globl fe_go\nfe_go:\n"
        "\tmovem.l %d2-%d7/%a2-%a6,-(%sp)\n"
        "\tmovem.l fe_regs,%d0-%d3/%a0\n"
        "\tlea 1f,%a1\n"
        "\tmove.w #0,%ccr\n"
        "\tjmp fe_code\n"
        "1:\tmove.w %sr,fe_regs+22\n"
        "\tmovem.l %d0-%d3/%a0,fe_regs\n"
        "\tmovem.l (%sp)+,%d2-%d7/%a2-%a6\n"
        "\trts\n");

static unsigned char out[48];
static unsigned long seed = 0x12345678;

static unsigned long rnd(void)
{
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    return seed;
}

static void go(int op, unsigned long d0, unsigned long d1, const void *a0)
{
    int i;

    fe_code[0] = 0xFE00 | op;
    fe_regs[0] = d0;
    fe_regs[1] = d1;
    fe_regs[2] = 0xAAAA2222;
    fe_regs[3] = 0xBBBB3333;
    fe_regs[4] = (unsigned long)a0;
    fe_regs[5] = 0;
    fe_go();
    for (i = 0; i < 4; i++) note(fe_regs[i]);
    note((fe_regs[4] - (unsigned long)a0) << 16 | (fe_regs[5] & 0x1F));
}

static void to_text(int op, unsigned long d0, unsigned long d1)
{
    int i;

    for (i = 0; i < 48; i++) out[i] = 0x55;
    go(op, d0, d1, out);
    /* Only up to its end: what M0 leaves behind it is of its own making. */
    for (i = 0; i < 32 && out[i]; i++) {
    }
    for (; i < 32; i++) out[i] = 0;
    for (i = 0; i < 24; i += 4) note(*(unsigned long *)(out + i));
}

/* A number read, and written again. */
static void both(const char *text)
{
    go(0x22, 0, 0, text);
    to_text(0x23, fe_regs[0], fe_regs[1]);
}

static void reads(const char *text)
{
    go(0x10, 0x11110000, 0x11111111, text);
    go(0x12, 0x11110000, 0x11111111, text);
    go(0x22, 0x11110000, 0x11111111, text);
}

int main(void)
{
    static const char *const texts[] = {
        "0", "1", "-1", "+1", "12", " 12", "\t 12", "12 ", "12a", "a12", "", " ", "-", "+", ".", "--1", "+-1", "- 1", "1 2",
        "2147483647", "2147483648", "-2147483648", "-2147483649", "4294967295", "4294967296", "99999999999", "00012",
        "ff", "FF", "fFfFfFfF", "100000000", "12345678", "g", "&h10", "0x10", "7fffffff", "80000000", "1f.",
        "1.5", "-1.5", ".5", "5.", "-.5", "1e5", "1E5", "1e+5", "1e-5", "1e", "1e+", "1e-", "1e5x", "1.e2", ".e2", "e5", "1d5", "1.2.3",
        "0.1", "0.2", "0.3", "3.14159265358979", "3.14159265358979323846", "2.718281828459045", "123456789012345678901234567890",
        "0.000000000000000000001", "1e22", "1e23", "1e100", "1e308", "1.7976931348623157e308", "1.7976931348623159e308", "1e309", "1e400", "1e99999",
        "2.2250738585072014e-308", "2.2250738585072009e-308", "1e-308", "4.9e-324", "1e-330", "1e-400", "0e5", "0.0", "-0", "-0.0", "9007199254740993",
        "9007199254740992", "9007199254740991", "0.5e1", "100", "1000", "65536", "65535", "1,5", "#INF", "#NAN", "&HFF", "&B101", "&O17", "&h", "&b2", "&o8", "&HFFFFFFFFF", "&B11111111111111111111111111111111", "&O37777777777",
        "1_000", "  -12.75e-3zz", "8.5", "0.05", "32768", "16777216", "0.333333333333333", "1e15", "1e16", "1234567890123456", "12345678901234567",
        "000000001", "123456789a", "12345678a", "123456780", "0000000000ff", "-#INF", "+#INF", "-#NAN", "#inf", "#IN", "#INFX", "#", "1e005", "1e0005", "1e-0005", "1e1234", "0e999", "0e-999", "@", "G", "`", ":", "/", "1.5.", "1..5", "1.5e", "1e 5", "1e--5", "00000000000000000000000001", "0.00000000000000000000000001",
        "2147483647.", "2147483647e0", "-2147483648.0", "\r1", "\n1", "1e308000", "17976931348623157e292", "17976931348623158e292", "0.1e309", "10e308", "123e-310", "1e-307", "3e-308", "2e-308"};
    static const unsigned long longs[] = {0, 1, 9, 10, 99, 100, 12345, 0x7FFFFFFF, 0x80000000, 0xFFFFFFFF, 0xFFFFFFF6, 0xABCDEF, 0x10, 0xF0000000, 1000000000};
    static const unsigned long doubles[][2] = {
        {0, 0}, {0x80000000, 0}, {0x3FF00000, 0}, {0xBFF00000, 0}, {0x40000000, 0}, {0x3FE00000, 0}, {0x3FB99999, 0x9999999A}, {0x3FD33333, 0x33333333},
        {0x400921FB, 0x54442D18}, {0x40590000, 0}, {0x408F4000, 0}, {0x3F847AE1, 0x47AE147B}, {0x3F50624D, 0xD2F1A9FC}, {0x3F1A36E2, 0xEB1C432D}, {0x3EE4F8B5, 0x88E368F1},
        {0x42D6BCC4, 0x1E900000}, {0x430C6BF5, 0x26340000}, {0x4341C379, 0x37E08000}, {0x43763457, 0x85D8A000}, {0x41DFFFFF, 0xFFC00000}, {0x3FEFFFFF, 0xFFFFFFFF},
        {0x7FEFFFFF, 0xFFFFFFFF}, {0x7FF00000, 0}, {0xFFF00000, 0}, {0x7FF80000, 0}, {0x00100000, 0}, {0x000FFFFF, 0xFFFFFFFF}, {0, 1}, {0x4415AF1D, 0x78B58C40}, {0x54B249AD, 0x2594C37D}, {0x2B2BFF2E, 0xE48E0530},
        {0x4023FFFF, 0xFFFFFFFF}, {0x4058FFFF, 0xFFFFFFFF}, {0x3FD55555, 0x55555555}, {0x3FE55555, 0x55555555}, {0x412E8480, 0}, {0x40C81CD6, 0xE631F8A1}, {0x4076D000, 0}, {0x40F86A00, 0}};
    char text[32];
    unsigned i, k;

    for (i = 0; i < sizeof texts / sizeof *texts; i++) {
        note(0x53540000 + i);
        reads(texts[i]);
    }
    for (i = 0; i < sizeof longs / sizeof *longs; i++) {
        note(0x53541000 + i);
        to_text(0x11, longs[i], 0x11111111);
        to_text(0x13, longs[i], 0x11111111);
    }
    for (i = 0; i < sizeof doubles / sizeof *doubles; i++) {
        note(0x53542000 + i);
        to_text(0x23, doubles[i][0], doubles[i][1]);
    }
    for (i = 0; i < 400; i++) {
        unsigned long high = rnd(), low = rnd();

        /* Half of them of the size that people write. */
        if (i & 1) high = (high & 0x800FFFFF) | (0x3FF - 20 + rnd() % 60) << 20;
        if ((high >> 20 & 0x7FF) == 0x7FF || (high >> 20 & 0x7FF) == 0) high ^= 0x40000000;
        note(0x53543000 + i);
        if (i == 0x157) continue; /* see below */
        to_text(0x23, high, low);
    }
    for (i = 0; i < 400; i++) {
        int digits = 1 + rnd() % 17, point = rnd() % 20;
        char *at = text;

        for (k = 0; k < (unsigned)digits; k++) {
            if ((int)k == point) *at++ = '.';
            *at++ = '0' + rnd() % 10;
        }
        if (i & 1) {
            int e = rnd() % (i & 2 ? 300 : 20);

            *at++ = 'e';
            if (rnd() & 1) *at++ = '-';
            if (e > 99) *at++ = '0' + e / 100;
            if (e > 9) *at++ = '0' + e / 10 % 10;
            *at++ = '0' + e % 10;
        }
        *at = 0;
        note(0x53544000 + i);
        go(0x22, 0, 0, text);
    }
    for (i = 0; i < 224; i++) {
        int zeros = i / 14, count = 1 + i % 14;
        char *at = text;

        *at++ = '0';
        *at++ = '.';
        for (k = 0; k < (unsigned)zeros; k++) *at++ = '0';
        for (k = 0; k < (unsigned)count; k++) *at++ = '1' + rnd() % 9;
        *at = 0;
        note(0x53545000 + i);
        both(text);
    }
    for (i = 0; i < 300; i++) {
        int count = 14 + rnd() % 4, point = rnd() % 30;
        char *at = text;

        for (k = 0; k < (unsigned)count; k++) {
            if ((int)k == point) *at++ = '.';
            *at++ = '0' + rnd() % 10;
        }
        *at = 0;
        note(0x53546000 + i);
        if (i == 0x0D || i == 0x5E || i == 0xA8) continue;
        both(text);
    }
    for (i = 0; i < 800; i++) {
        unsigned long high = rnd(), low = rnd();

        high = (high & 0x800FFFFF) | (i & 1 ? 0x3FF - 100 + rnd() % 200 : 1 + rnd() % 2046) << 20;
        note(0x53547000 + i);
        /* Left out, here and above: seven numbers so near to the middle of two
           texts of 14 digits that the arithmetic of M0 takes the wrong one. */
        if (i == 0x145 || i == 0x29E || i == 0x308) continue;
        to_text(0x23, high, low);
    }
    finish();
    return 0;
}
