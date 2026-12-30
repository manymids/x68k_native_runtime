/* How long a call takes, in units of 500 cycles, by the MFP's timer D.
 *
 * For each case the table has its number, how often it was made, and the units
 * it took. Cases 0 to 2 are the loop with no call in it. PART chooses the
 * calls: 1 text, 2 graphics, 3 the other IOCS calls, 4 DOS, 5 FLOAT2.X,
 * 6 and 7 the sizes of a drawing. */
#define MARKER 0x434F5354 /* COST */
#define TABLE 4000
#include "../exec/common.h"

#define B(at) (*(volatile unsigned char *)(at))
#define W(at) (*(volatile unsigned short *)(at))

static volatile unsigned long wraps;
static unsigned long args[8]; /* d0-d5, a1, a2 */
static volatile unsigned long left;
static unsigned char buf[40000];
static char line[200];
static const char *file = "A:\\COST.TMP";

__attribute__((interrupt_handler)) static void wrap(void) { wraps++; B(0xE88011) = 0xEF; }

static unsigned long now(void)
{
    unsigned long w, t;

    do {
        w = wraps;
        t = B(0xE88025);
    } while (w != wraps || (B(0xE8800D) & 0x10));
    return w * 256 + (256 - (t ? t : 256));
}

#define LOOP(name, code)                                                              \
    static void name(void)                                                            \
    {                                                                                 \
        __asm__ volatile("1:\tmovem.l %0,%%d0-%%d5/%%a1-%%a2\n\t" code                \
                         "subq.l #1,%1\n\tbne.s 1b"                                   \
                         : : "m"(*args), "m"(left)                                    \
                         : "d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7", "a0", "a1", \
                           "a2", "a3", "a4", "cc", "memory");                         \
    }
LOOP(empty, "")
LOOP(trap, "trap #15\n\t")
#define DOS(name, op) LOOP(name, "movem.l %%d0-%%d2,-(%%sp)\n\t.short 0xFF" #op "\n\tlea 12(%%sp),%%sp\n\t")
LOOP(pushes, "movem.l %%d0-%%d2,-(%%sp)\n\tlea 12(%%sp),%%sp\n\t")
DOS(d02, 02) DOS(d06, 06) DOS(d09, 09) DOS(d0b, 0B) DOS(d19, 19) DOS(d23, 23) DOS(d25, 25)
DOS(d30, 30) DOS(d35, 35) DOS(d3f, 3F) DOS(d40, 40) DOS(d42, 42) DOS(d44, 44)
DOS(d47, 47) DOS(d4a, 4A) DOS(d4e, 4E) DOS(d51, 51) DOS(d83, 83) DOS(d36, 36)
LOOP(alloc, "movem.l %%d0-%%d2,-(%%sp)\n\t.short 0xFF48\n\tmove.l %%d0,(%%sp)\n\t.short 0xFF49\n\tlea 12(%%sp),%%sp\n\t")
LOOP(reopen, "movem.l %%d0-%%d2,-(%%sp)\n\t.short 0xFF3D\n\tmove.w %%d0,(%%sp)\n\t.short 0xFF3E\n\tlea 12(%%sp),%%sp\n\t")
LOOP(reread, "movem.l %%d0-%%d2,-(%%sp)\n\t.short 0xFF3F\n\tclr.l 2(%%sp)\n\tclr.w 6(%%sp)\n\t.short 0xFF42\n\tlea 12(%%sp),%%sp\n\t")

static void time(unsigned long name, void (*loop)(void))
{
    unsigned long count = PART >= 8 ? 1 : 4, from, took;

    for (;;) {
        from = now();
        left = count;
        loop();
        took = now() - from;
        if (took >= 400 || count >= 4096) break;
        count = took < 20 ? count * 8 : count * 2;
    }
    note(name);
    note(count);
    note(took);
}

static void io(int call, int variant, long d1, long d2, long d3, long d4, const void *a1, const void *a2)
{
    args[0] = call; args[1] = d1; args[2] = d2; args[3] = d3; args[4] = d4; args[5] = 0;
    args[6] = (unsigned long)a1; args[7] = (unsigned long)a2;
    time(0x10000UL | call << 8 | variant, trap);
}

/* A DOS call with up to 12 bytes of arguments. */
static void dc(int call, int variant, void (*loop)(void), unsigned long a, unsigned long b, unsigned long c)
{
    args[0] = a; args[1] = b; args[2] = c;
    time(0x20000UL | call << 8 | variant, loop);
}

static const void *w(int count, const short *from)
{
    static short packet[12];
    int i;

    for (i = 0; i < count; i++) packet[i] = from[i];
    return packet;
}
#define P(...) w(sizeof((short[]){__VA_ARGS__}) / 2, (short[]){__VA_ARGS__})
#define HI(p) (short)((unsigned long)(p) >> 16), (short)(unsigned long)(p)

static void iocs(long d0, long d1, long d2)
{
    args[0] = d0; args[1] = d1; args[2] = d2; left = 1; trap();
}

static void text(void)
{
    static const short sides[] = {8, 16, 24, 64, 256};
    int i, n;

    io(0x20, 0, 'A', 0, 0, 0, 0, 0); io(0x20, 1, 0x8ABF, 0, 0, 0, 0, 0); io(0x20, 2, 13, 0, 0, 0, 0, 0);
    io(0x23, 0, 3, 3, 0, 0, 0, 0);
    for (n = 1, i = 0; i < 4; i++, n *= 4) { line[0] = 13; for (left = 1; left <= n; left++) line[left] = 'x'; line[n + 1] = 0; io(0x21, n + 1, 0, 0, 0, 0, line, 0); }
    io(0x22, 0, 3, 0, 0, 0, 0, 0);
    iocs(0x23, 0, 30); io(0x24, 0, 0, 0, 0, 0, 0, 0); iocs(0x23, 0, 0); io(0x25, 0, 0, 0, 0, 0, 0, 0);
    io(0x26, 0, 1, 0, 0, 0, 0, 0); io(0x27, 0, 1, 0, 0, 0, 0, 0); io(0x28, 0, 1, 0, 0, 0, 0, 0); io(0x29, 0, 1, 0, 0, 0, 0, 0);
    iocs(0x23, 10, 10);
    for (i = 0; i < 3; i++) { io(0x2A, i, i, 0, 0, 0, 0, 0); iocs(0x23, 10, 10); }
    for (i = 0; i < 3; i++) { io(0x2B, i, i, 0, 0, 0, 0, 0); iocs(0x23, 10, 10); }
    iocs(0x23, 0, 5); io(0x2C, 1, 1, 0, 0, 0, 0, 0); io(0x2C, 5, 5, 0, 0, 0, 0, 0); io(0x2D, 1, 1, 0, 0, 0, 0, 0); io(0x2D, 5, 5, 0, 0, 0, 0, 0);
    io(0x2F, 8, 3, 4, 4, 7, "ABCDEFGH", 0); io(0x2F, 32, 3, 4, 4, 31, "ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEF", 0);
    io(0x1E, 0, 0, 0, 0, 0, 0, 0); io(0x1F, 0, 0, 0, 0, 0, 0, 0); io(0xAF, 0, 0, 0, 0, 0, 0, 0); io(0xAE, 0, 0, 0, 0, 0, 0, 0); io(0x1F, 1, 0, 0, 0, 0, 0, 0);
    io(0x16, 0, 'A', 8, 0, 0, 0, 0); io(0x16, 1, 0x8ABF, 8, 0, 0, 0, 0);
    io(0x19, 0, 8L << 16 | 'A', 0, 0, 0, buf, 0); io(0x19, 1, 8L << 16 | 0x8ABF, 0, 0, 0, buf, 0); io(0x19, 2, 12L << 16 | 0x8ABF, 0, 0, 0, buf, 0);
    io(0x0F, 0, 8L << 16 | 0xEB9F, 0, 0, 0, buf, 0);
    io(0x13, 0, 1, -1, 0, 0, 0, 0); io(0x14, 0, 1, -1, 0, 0, 0, 0); io(0x15, 0, 1, 0, 0, 0, 0, 0); io(0x15, 1, 3, 0, 0, 0, 0, 0); iocs(0x15, 1, 0);
    for (i = 0; i < 5; i++) {
        n = sides[i];
        *(short *)buf = n; *(short *)(buf + 2) = n;
        io(0x1A, i, 64, 64, 0, 0, buf, 0); io(0x1B, i, 64, 64, 0, 0, buf, 0); io(0x1B, 16 + i, 67, 64, 0, 0, buf, 0);
        io(0x1C, i, 67, 64, 0, 0, buf, P(0, 0, 1023, 1023));
        io(0x17, i, n / 8 - 1, n - 1, 0, 0, (void *)0xE00000, buf); io(0x18, i, n / 8 - 1, n - 1, 0, 0, (void *)0xE00000, buf);
        io(0xD3, i, 0, 0, 0, 0, P(0, 64, 64, n, -1), 0); io(0xD4, i, 0, 0, 0, 0, P(0, 64, 64, n, -1), 0);
        io(0xD6, i, 0, 0, 0, 0, P(0, 64, 64, n, n, -1), 0); io(0xD7, i, 0, 0, 0, 0, P(0, 64, 64, n, n, -1), 0);
        io(0xD8, i, 0, 0, 0, 0, P(0, 64, 64, n, n), 0);
        io(0xDF, i, 0x8090, n / 8, 3, 0, 0, 0);
    }
    io(0x1D, 0, 0, 0, 0, 0, 0, 0);
}

static void graphic(void)
{
    static const short sides[] = {1, 8, 32, 100, 200};
    int i, n;

    io(0x90, 0, 0, 0, 0, 0, 0, 0);
    io(0x91, 0, -1, 0, 0, 0, 0, 0); io(0x92, 0, -1, 0, 0, 0, 0, 0); io(0x93, 0, -1, 0, 0, 0, 0, 0); io(0x94, 0, 1, -1, 0, 0, 0, 0);
    io(0xB1, 0, 0, 0, 0, 0, 0, 0); io(0xB2, 0, 1, 0, 0, 0, 0, 0); io(0xB3, 0, 0, 0, 0, 0, 0, 0); io(0xB4, 0, 0, 0, 511, 511, 0, 0);
    io(0xB6, 0, 0, 0, 0, 0, P(5, 5, 3), 0); io(0xB7, 0, 0, 0, 0, 0, P(5, 5, 0), 0);
    for (i = 0; i < 5; i++) {
        n = sides[i];
        io(0xB8, i, 0, 0, 0, 0, P(9, 9, 8 + n, 9, 3, -1), 0); io(0xB8, 16 + i, 0, 0, 0, 0, P(9, 9, 9, 8 + n, 3, -1), 0);
        io(0xB8, 32 + i, 0, 0, 0, 0, P(9, 9, 8 + n, 8 + n, 3, -1), 0);
        io(0xB9, i, 0, 0, 0, 0, P(9, 9, 8 + n, 8 + n, 3, -1), 0); io(0xBA, i, 0, 0, 0, 0, P(9, 9, 8 + n, 8 + n, 3), 0);
        io(0xBB, i, 0, 0, 0, 0, P(250, 250, n, 3, 0, 360, 256), 0);
        if (i < 4) { io(0xBE, i, 0, 0, 0, 0, P(9, 9, 8 + n, 8 + n, HI(buf), HI(buf + 39999)), 0); io(0xBF, i, 0, 0, 0, 0, P(9, 9, 8 + n, 8 + n, HI(buf), HI(buf + 39999)), 0); }
    }
    io(0xBD, 1, 0, 0, 0, 0, P(9, 9, HI("A"), 0x0101, 3, 0x0100), 0); io(0xBD, 4, 0, 0, 0, 0, P(9, 9, HI("ABCD"), 0x0101, 3, 0x0100), 0); io(0xBD, 17, 0, 0, 0, 0, P(9, 9, HI("A"), 0x0202, 3, 0x0100), 0);
}

static void others(void)
{
    int i;

    io(0x01, 0, 0, 0, 0, 0, 0, 0); io(0x02, 0, 0, 0, 0, 0, 0, 0); io(0x04, 0, 3, 0, 0, 0, 0, 0);
    io(0x11, 0, -1, 0, 0, 0, 0, 0); io(0x12, 0, 0x501010, 0, 0, 0, 0, 0); io(0x10, 0, -1, 0, 0, 0, 0, 0);
    io(0x3B, 0, 0, 0, 0, 0, 0, 0);
    io(0x50, 0, 0x07E60101, 0, 0, 0, 0, 0); io(0x52, 0, 0x0A1010, 0, 0, 0, 0, 0); io(0x54, 0, 0, 0, 0, 0, 0, 0); io(0x55, 0, 0x03460101, 0, 0, 0, 0, 0);
    io(0x56, 0, 0, 0, 0, 0, 0, 0); io(0x57, 0, 0x101010, 0, 0, 0, 0, 0); io(0x58, 0, 0, 0, 0, 0, "2020/01/01", 0); io(0x59, 0, 0, 0, 0, 0, "10:10:10", 0);
    io(0x5A, 0, 0x07E40101, 0, 0, 0, buf, 0); io(0x5B, 0, 0x101010, 0, 0, 0, buf, 0); io(0x5C, 0, 1, 0, 0, 0, buf, 0); io(0x7F, 0, 0, 0, 0, 0, 0, 0);
    io(0x74, 0, 0, 0, 0, 0, 0, 0); io(0x75, 0, 0, 0, 0, 0, 0, 0); io(0x76, 0, 100L << 16 | 100, 0, 0, 0, 0, 0); io(0x77, 0, 0, 500L << 16 | 500, 0, 0, 0, 0); io(0x73, 0, 0, 0, 0, 0, 0, 0);
    io(0x80, 0, 0x40, 0, 0, 0, (void *)W32(0x100), 0);
    io(0x82, 0, 0, 0, 0, 0, buf, 0); io(0x83, 0, 0, 0, 0, 0, buf, 0); io(0x84, 0, 0, 0, 0, 0, buf, 0);
    io(0x86, 0, 0, 0, 0, 0, buf, 0); io(0x87, 0, 0, 0, 0, 0, buf, 0); io(0x88, 0, 0, 0, 0, 0, buf, 0);
    io(0x85, 0, 15, 0, 0, 0, buf, buf + 100); io(0x85, 1, 255, 0, 0, 0, buf, buf + 1000); io(0x89, 0, 15, 0, 0, 0, buf, buf + 100); io(0x89, 1, 255, 0, 0, 0, buf, buf + 1000);
    io(0x68, 0, 0x20, 0, 0, 0, 0, 0); io(0x69, 0, 0, 0, 0, 0, 0, 0); io(0x66, 0, 0, 0, 0, 0, 0, 0);
    iocs(0x10, 6, 0);
    io(0xC1, 0, 0, 0, 0, 0, 0, 0); io(0xC2, 0, 0, 0, 0, 0, 0, 0); io(0xC3, 0, 1, 0, 0, 0, 0, 0);
    io(0xC4, 0, 1, 0, 0, 0, buf, 0); io(0xC4, 1, 1, 1, 0, 0, buf, 0); io(0xC5, 0, 1, 0, 0, 0, buf, 0); io(0xC5, 1, 1, 1, 0, 0, buf, 0);
    io(0xC6, 0, 0x80000000, 0, 0, 0, 0, 0); io(0xC7, 0, 0x80000000, 0, 0, 0, 0, 0); io(0xC8, 0, 0x80000000, 0, 0, 0, 0, 0); io(0xC9, 0, 0, 0, 0, 0, 0, 0);
    io(0xCA, 0, 0, 0, 0, 0, 0, 0); io(0xCB, 0, 0, 0, 0, 0, 0, 0); io(0xCC, 0, 0, 0, 0, 0, 0, 0); io(0xCD, 0, 0, 1, 1, 0, 0, 0); io(0xCE, 0, 0, 1, 1, 0, 0, 0); io(0xCF, 0, 0x80000001, -1, 1, 0, 0, 0);
    iocs(0x10, 16, 0);
    (void)i;
}

/* `_FILL` in another color and then `_PAINT` over it, which has to work each time. */
static short square[6], paint[8];
LOOP(refill, "move.l %%a2,%%a4\n\ttrap #15\n\tmove.l #0xBC,%%d0\n\tmove.l %%a4,%%a1\n\ttrap #15\n\t")

static void paints(void)
{
    static const short sides[] = {8, 32, 100};
    int i;

    for (i = 0; i < 3; i++) {
        square[0] = square[1] = 9; square[2] = square[3] = 8 + sides[i]; square[4] = 5;
        paint[0] = paint[1] = 12; paint[2] = 7;
        *(long *)(paint + 3) = (long)buf; *(long *)(paint + 5) = (long)(buf + 39999);
        args[0] = 0xBA; args[6] = (unsigned long)square; args[7] = (unsigned long)paint;
        time(0x1BC00UL | i, refill);
    }
}

/* The $FE calls, with numbers of an ordinary size. */
static unsigned short fe[4] = {0, 0x4E75};
LOOP(reals, "movem.l %%d4-%%d5,-(%%sp)\n\tlea fe_text,%%a0\n\tjsr (%%a1)\n\taddq.l #8,%%sp\n\t")
LOOP(noreals, "movem.l %%d4-%%d5,-(%%sp)\n\tlea fe_text,%%a0\n\tjsr (%%a2)\n\taddq.l #8,%%sp\n\t")
char fe_text[64];
static const unsigned short rts = 0x4E75;

static void floats(void)
{
    static const unsigned char codes[] = {
        0x00, 0x01, 0x02, 0x04, 0x05, 0x06, 0x08, 0x09, 0x0D, 0x0E, 0x10, 0x12, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F, 0x29, 0x2B, 0x2C,
        0x2D, 0x2E, 0x36, 0x37, 0x59, 0x5B, 0x5C, 0x5D, 0x5E};
    unsigned i;

    args[0] = 12345; args[1] = 67; args[2] = 67; args[3] = 3; args[6] = (unsigned long)fe; args[7] = (unsigned long)&rts;
    time(2, noreals);
    for (i = 0; i < sizeof codes; i++) {
        int c = codes[i], single = c >= 0x50 || c == 0x1E, whole = c < 0x1B || c == 0x1C;
        fe[0] = 0xFE00 | c;
        fe_text[0] = '1'; fe_text[1] = '2'; fe_text[2] = '.'; fe_text[3] = '5'; fe_text[4] = 0;
        if (whole) { args[0] = 12345; args[1] = 67; args[2] = 67; args[3] = 0; }
        else if (single) { args[0] = 0x406CCCCD; args[1] = 0x3FF33333; }
        else { args[0] = 0x400D9999; args[1] = 0x9999999A; args[2] = 0x3FFE6666; args[3] = 0x66666666; }
        time(0x30000UL | c << 8, reals);
    }
}

static void files(void)
{
    unsigned long at = (unsigned long)buf;
    long h;
    int i, n;

    args[0] = args[1] = args[2] = 0;
    time(1, pushes);
    dc(0x02, 0, d02, 13L << 16, 0, 0);
    for (n = 1, i = 0; i < 4; i++, n *= 4) {
        line[0] = 13; for (left = 1; left <= n; left++) line[left] = 'x'; line[n + 1] = 0;
        dc(0x09, n + 1, d09, (unsigned long)line, 0, 0);
        dc(0x40, n + 1, d40, 1L << 16 | (unsigned long)line >> 16, (unsigned long)line << 16, (n + 1L) << 16);
    }
    dc(0x06, 0, d06, 0x00FE0000, 0, 0); dc(0x0B, 0, d0b, 0, 0, 0); dc(0x19, 0, d19, 0, 0, 0);
    dc(0x23, 3, d23, 3L << 16 | 3, 3L << 16, 0); dc(0x23, 0, d23, 13, 0, 0);
    dc(0x35, 0, d35, 0x40L << 16, 0, 0); dc(0x25, 0, d25, 0x40L << 16 | W(0x100), (unsigned long)W(0x102) << 16, 0);
    dc(0x30, 0, d30, 0, 0, 0); dc(0x51, 0, d51, 0, 0, 0);
    dc(0x36, 0, d36, at >> 16, at << 16, 0); dc(0x47, 0, d47, at >> 16, at << 16, 0);
    dc(0x44, 0, d44, 1, 0, 0); dc(0x48, 0, alloc, 4096, 0, 0);
    dc(0x83, 0, d83, (unsigned long)"path", 0, at);
    h = CALL(0x3C, LONG(file), 0x20);
    CALL(0x40, h, LONG(buf), LONG(16384L)); CALL(0x3E, h);
    dc(0x3D, 0, reopen, (unsigned long)file, 0, 0);
    dc(0x4E, 0, d4e, at, (unsigned long)file, 0x20L << 16);
    h = CALL(0x3D, LONG(file), 0);
    dc(0x42, 0, d42, h << 16, 0, 0);
    for (n = 1, i = 0; i < 8; i++, n *= 4) dc(0x3F, i, reread, h << 16 | at >> 16, at << 16 | n >> 16, (unsigned long)n << 16);
    CALL(0x3E, h); CALL(0x41, LONG(file));
}

/* Sizes and places that decide which bytes a call touches. The model is fitted
 * to those of part 6; part 7 has others, that only check it. */
#if PART == 7
static const short xs[] = {70, 75}, ws[] = {3, 12, 23, 45, 150, 400};
static const short slopes[][2] = {{20, 7}, {7, 20}, {150, 40}, {40, 150}, {60, 1}, {1, 60}, {3, 2}, {250, 249}};
static const short rounds[][5] = {{250, 250, 20, 0, 360}, {250, 250, 70, 0, 360}, {250, 250, 350, 0, 360}, {30, 30, 80, 0, 360}, {250, 250, 60, 0, 120}};
#else
static const short xs[] = {64, 65, 71}, ws[] = {1, 5, 8, 9, 16, 33, 40, 100, 300};
static const short slopes[][2] = {{5, 3}, {100, 10}, {10, 100}, {200, 77}, {5, 1}, {1, 5}, {100, 1}, {1, 100}, {2, 2}, {30, 90}};
static const short rounds[][5] = {{250, 250, 3, 0, 360}, {250, 250, 40, 0, 360}, {250, 250, 300, 0, 360}, {10, 250, 100, 0, 360}, {10, 10, 100, 0, 360}, {250, 250, 100, 0, 90}, {250, 250, 100, 90, 270}};
#endif
#define COUNT(list) (int)(sizeof(list) / sizeof(*(list)))

/* The name is the call, and the number of the case. */
static void sized(int call, int number, long d1, long d2, const void *a1, const void *a2)
{
    args[0] = call; args[1] = d1; args[2] = d2; args[3] = args[4] = args[5] = 0;
    args[6] = (unsigned long)a1; args[7] = (unsigned long)a2;
    time((unsigned long)call << 16 | 0x40000000 | number, trap);
}

static void sizes(void)
{
    int i, k, h;

    for (i = 0; i < COUNT(xs); i++) {
        for (k = 0; k < COUNT(ws); k++) {
            int x = xs[i], w1 = ws[k], number = i << 8 | k << 4;

            for (h = 1; h <= 33; h += 32) {
                if (w1 <= 100) {
                    *(short *)buf = w1; *(short *)(buf + 2) = h;
                    sized(0x1A, number, x, 64, buf, 0); sized(0x1B, number, x, 64, buf, 0);
                    sized(0x1C, number, x, 64, buf, P(0, 0, 1023, 1023));
                }
                sized(0xD6, number, 0, 0, P(0, x, 64, w1, h, -1), 0);
                sized(0xD7, number, 0, 0, P(0, x, 64, w1, h, -1), 0);
                sized(0xD8, number, 0, 0, P(0, x, 64, w1, h), 0);
                number++;
            }
            sized(0xD3, number, 0, 0, P(0, x, 64, w1, -1), 0);
        }
    }
    /* Drawing before the graphics are on. */
    iocs(0x10, 16, 0);
    for (i = 0; i < 2; i++) {
        sized(0xB6, 0xF00 | i, 0, 0, P(5, 5, 3), 0); sized(0xB8, 0xF00 | i, 0, 0, P(9, 9, 80, 70, 3, -1), 0);
        sized(0xB9, 0xF00 | i, 0, 0, P(9, 9, 80, 70, 3, -1), 0); sized(0xBA, 0xF00 | i, 0, 0, P(9, 9, 80, 70, 3), 0);
        sized(0xBB, 0xF00 | i, 0, 0, P(250, 250, 50, 3, 0, 360, 256), 0);
        sized(0xBD, 0xF00 | i, 0, 0, P(9, 9, HI("ABC"), 0x0101, 3, 0x0100), 0);
        if (i == 0) { iocs(0x10, 4, 0); iocs(0x90, 0, 0); }
    }
    for (i = 0; i < COUNT(slopes); i++) {
        int x = 8 + slopes[i][0], y = 8 + slopes[i][1];

        sized(0xB8, i, 0, 0, P(9, 9, x, y, 3, -1), 0); sized(0xB9, i, 0, 0, P(9, 9, x, y, 3, -1), 0);
        sized(0xBA, i, 0, 0, P(9, 9, x, y, 3), 0);
        if (slopes[i][0] <= 150 && slopes[i][1] <= 100) {
            sized(0xBE, i, 0, 0, P(9, 9, x, y, HI(buf), HI(buf + 39999)), 0); sized(0xBF, i, 0, 0, P(9, 9, x, y, HI(buf), HI(buf + 39999)), 0);
        }
    }
    /* Partly and wholly outside the window. */
    sized(0xB8, 0x10, 0, 0, P(-50, 10, 60, 90, 3, -1), 0); sized(0xBA, 0x10, 0, 0, P(-50, -50, 60, 60, 3), 0);
    sized(0xB9, 0x10, 0, 0, P(-50, -50, 60, 60, 3, -1), 0); sized(0xB8, 0x11, 0, 0, P(-50, -10, -60, -90, 3, -1), 0);
    sized(0xBA, 0x11, 0, 0, P(-50, -50, -10, -10, 3), 0); sized(0xB9, 0x11, 0, 0, P(-50, -50, -10, -10, 3, -1), 0);
    for (i = 0; i < COUNT(rounds); i++) {
        const short *r = rounds[i];

        sized(0xBB, i, 0, 0, P(r[0], r[1], r[2], 3, r[3], r[4], 256), 0);
        sized(0xBB, 0x20 | i, 0, 0, P(r[0], r[1], r[2], 3, r[3], r[4], 128), 0);
    }
    iocs(0x10, 16, 0);
}

/* Drawing that a window or a clip cuts, and ellipses and arcs, at places drawn
 * by lot. The model is fitted to those of part 8; part 9 has others, that only
 * check it. */
static unsigned long lot = PART;

static int upto(int from, int to)
{
    lot = lot * 1103515245UL + 12345;
    return from + (short)((lot >> 16 & 0x7FFF) % (unsigned)(to - from + 1));
}

static void several(short *into, int count, int from, int to)
{
    while (count--) *into++ = upto(from, to);
}

static void window(const short *w)
{
    args[0] = 0xB4; args[1] = w[0]; args[2] = w[1]; args[3] = w[2]; args[4] = w[3]; left = 1; trap();
}

static void cut(void)
{
    static short w1[4], p[4], r[4];
    int i;

    for (i = 0; i < 70; i++) {
        int x = upto(16, 200), width = upto(1, 120), h = upto(3, 30);

        /* The ROM takes a second for a clip that leaves one line, or does not
         * come back. */
        r[0] = x + upto(-20, 60); r[1] = 64 + upto(-6, h - 2);
        r[2] = x + width - 1 - upto(-20, 60); r[3] = upto(r[1] < 64 ? 65 : r[1] + 1, 64 + h);
        if (r[2] < r[0]) r[2] = r[0];
        *(short *)buf = width; *(short *)(buf + 2) = h;
        sized(0x1C, i, x, 64, buf, r);
    }
    iocs(0x10, 4, 0); iocs(0x90, 0, 0);
    for (i = 0; i < 40; i++) {
        several(p, 2, 0, 360); r[0] = upto(1, 200); r[1] = upto(16, 900);
        sized(0xBB, i, 0, 0, P(256, 256, r[0], 3, p[0], p[1], r[1]), 0);
        sized(0xBB, 0x40 | i, 0, 0, P(256, 256, r[0], 3, 0, 360, r[1]), 0);
    }
    for (i = 0; i < 40; i++) {
        several(w1, 2, 0, 400); w1[2] = w1[0] + upto(8, 110); w1[3] = w1[1] + upto(8, 110);
        if (i & 1) { w1[0] /= 4; w1[1] /= 4; }
        window(w1);
        several(p, 4, -60, 570);
        sized(0xB8, 0x100 | i, 0, 0, P(p[0], p[1], p[2], p[3], 3, -1), 0);
        sized(0xB8, 0x200 | i, 0, 0, P(p[0], upto(w1[1], w1[3]), p[2], p[3], 3, -1), 0);
        several(p + 1, 1, w1[1] - 8, w1[3] + 8);
        sized(0xB8, 0x300 | i, 0, 0, P(p[0], p[1], p[2], p[1], 3, -1), 0);
        sized(0xB8, 0x400 | i, 0, 0, P(p[1], p[0], p[1], p[2], 3, -1), 0);
        p[0] = upto(-60, w1[2]); p[1] = upto(-60, w1[3]); p[2] = p[0] + upto(1, 300); p[3] = p[1] + upto(1, 300);
        sized(0xB9, 0x100 | i, 0, 0, P(p[0], p[1], p[2], p[3], 3, -1), 0); sized(0xBA, 0x100 | i, 0, 0, P(p[0], p[1], p[2], p[3], 3), 0);
        p[2] = p[0] + upto(0, 40); p[3] = p[1] + upto(0, 40);
        sized(0xBE, 0x100 | i, 0, 0, P(p[0], p[1], p[2], p[3], HI(buf), HI(buf + 39999)), 0);
        sized(0xBF, 0x100 | i, 0, 0, P(p[0], p[1], p[2], p[3], HI(buf), HI(buf + 39999)), 0);
        p[2] = upto(1, 160); r[0] = upto(0, 1) ? 256 : upto(64, 600);
        sized(0xBB, 0x100 | i, 0, 0, P(p[0], p[1], p[2], 3, 0, 360, r[0]), 0);
        r[0] = upto(1, 3) << 8 | upto(1, 3); r[1] = upto(0, 1) << 8 | upto(0, 3);
        sized(0xBD, 0x100 | i, 0, 0, P(p[0], p[1], HI("ABCD"), r[0], 3, r[1]), 0);
    }
    iocs(0x10, 16, 0);
}

int main(void)
{
    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    dos(0x20, (unsigned long[]){0}, 4);
    B(0xE8801D) &= 0xF0;
    W32(0x44 * 4) = (unsigned long)wrap;
    B(0xE88025) = 0;
    B(0xE88009) |= 0x10; B(0xE88015) |= 0x10;
    B(0xE8801D) |= 7;
    time(0, empty);
#if PART == 1
    text();
#elif PART == 2
    iocs(0x10, 4, 0); graphic(); paints(); iocs(0x10, 16, 0);
#elif PART == 3
    others(); io(0x10, 16, 16, 0, 0, 0, 0, 0); io(0x10, 4, 4, 0, 0, 0, 0, 0); iocs(0x10, 16, 0);
#elif PART == 5
    floats();
#elif PART >= 8
    cut();
#elif PART >= 6
    sizes();
#else
    files();
#endif
    B(0xE88015) &= ~0x10; B(0xE88009) &= ~0x10; B(0xE8801D) &= 0xF0;
    finish();
    return 0;
}
