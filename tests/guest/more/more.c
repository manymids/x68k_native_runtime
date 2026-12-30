/* The DOS calls M3 had not: PART 1 the mode, 2 files, 3 characters, 4 the clock,
   5 areas that programs share. */
#define MARKER (0x4D4F5230 + PART) /* MOR1 on */
#define TABLE 3000
#include "../exec/common.h"

static unsigned char bytes[600];

static void text(const void *from, int count)
{
    const unsigned char *p = from;
    unsigned long sum = 0;
    int i;

    for (i = 0; i < count; i++) {
        sum = sum << 8 | p[i];
        if (i % 4 == 3) {
            note(sum);
            sum = 0;
        }
    }
    if (i % 4) note(sum);
}

static void fill(int value)
{
    int i;

    for (i = 0; i < 600; i++) bytes[i] = value;
}

#if PART == 1
static long seen[5];

/* `_SUPER` up, `bytes` further down, and `_SUPER` back. */
__attribute__((noinline)) static void there(long down)
{
    __asm__ volatile(
        "movem.l %%d2-%%d7/%%a2-%%a6,-(%%sp)\n\tmove.l %0,%%d3\n\tmove.l %1,%%a5\n\tlea -64(%%sp),%%sp\n\tmove.l %%sp,%%a4\n\t"
        "clr.l -(%%sp)\n\t.short 0xFF20\n\tmove.l %%d0,%%a3\n\t"
        "move.l %%sp,%%d4\n\tsub.l %%a4,%%d4\n\tmove.w %%sr,%%d6\n\t"
        "sub.l %%d3,%%sp\n\tmove.l %%a3,-(%%sp)\n\t.short 0xFF20\n\t"
        "move.l %%sp,%%d5\n\tsub.l %%a4,%%d5\n\tmove.w %%sr,%%d7\n\tmove.l %%a4,%%sp\n\t"
        "sub.l %%a3,%%d0\n\tmovem.l %%d0/%%d4/%%d5/%%d6/%%d7,(%%a5)\n\t"
        "lea 64(%%sp),%%sp\n\tmovem.l (%%sp)+,%%d2-%%d7/%%a2-%%a6"
        : : "d"(down), "a"(seen) : "d0", "d1", "a0", "a1", "cc", "memory");
}

/* `_SUPER(0)` in supervisor mode, and `_SUPER(stack)` twice from there. */
__attribute__((noinline)) static long twice(void)
{
    long d0;

    __asm__ volatile(
        "movem.l %%d2-%%d7/%%a2-%%a6,-(%%sp)\n\tclr.l -(%%sp)\n\t.short 0xFF20\n\tmove.l %%d0,(%%sp)\n\t"
        "clr.l -(%%sp)\n\t.short 0xFF20\n\taddq.l #4,%%sp\n\tmove.l %%d0,%%d3\n\t"
        ".short 0xFF20\n\taddq.l #4,%%sp\n\tmove.l %%d3,%%d0\n\tmovem.l (%%sp)+,%%d2-%%d7/%%a2-%%a6\n\tmove.l %%d0,%0"
        : "=d"(d0) : : "d0", "d1", "a0", "a1", "cc", "memory");
    return d0;
}

static void part(void)
{
    static const long downs[] = {0, 4, 8, 64, -4, -16, 0};
    int i, k;

    for (i = 0; i < 7; i++) {
        there(downs[i]);
        for (k = 0; k < 5; k++) note(seen[k] & (k > 2 ? 0xFFE0 : ~0UL));
    }
    note(twice());
    for (i = -3; i < 34; i++) {
        fill(0xEE);
        note(CALL(0xFA, i, LONG(bytes)));
        if (i == -3) text(bytes, 116);
    }
}
#endif

#if PART == 2 || PART == 8 || PART == 9
static void copy(const char *from)
{
    int i;

    fill(0xEE);
    for (i = 0; from[i]; i++) bytes[i] = from[i];
    bytes[i] = 0;
}

static long make(const char *name, int attribute)
{
    long handle;

    copy(name);
    handle = CALL(0x5A, LONG(bytes), attribute);
    note(handle);
    text(bytes, 32);
    return handle;
}

#endif

#if PART == 2
static void part(void)
{
    static const char *const names[] = {"ABC?????.TMP", "ABC????.TMP", "?", "??", "A?B?.X", "A0B9.??", "PLAIN.TXT", "\\SUBX\\T???.$$$", "NONE\\T???", "????????.???", "T0099???.A", "Z99?.Q", "A*.B", "", "NODOT???", "A?.B?"};
    int i, k;
    long h, g;

    dos(0x1F, 0, 0);
    CALL(0x39, LONG("\\SUBX"));
    for (i = 0; i < 16; i++) {
        for (k = 0; k < 3; k++) {
            h = make(names[i], k == 2 ? 0x21 : 0x20);
            if (h >= 0) note(CALL(0x3E, h));
        }
    }
    /* The number goes on past what is there. */
    for (i = 0; i < 12; i++) {
        h = make("N?.Q", 0x20);
        if (h >= 0) CALL(0x3E, h);
    }
    note(-1);
    /* _DUP0 */
    put("DATA", "0123456789abcdef", 16);
    h = CALL(0x3D, LONG("DATA"), 0);
    note(h);
    for (i = -1; i < 7; i++) {
        g = CALL(0x2F, i, h);
        note(g);
        if (g >= 0) {
            note(CALL(0x44, 0, i));
            if (i != 1 && i != 2) note(CALL(0x2F, i, g));
        }
    }
    for (i = 0; i < 5; i++) note(CALL(0x44, 0, i));
    note(CALL(0x2F, 0, 40));
    note(CALL(0x2F, 0, 90));
    note(CALL(0x3E, h));
    note(-2);
    /* _LOCK */
    h = CALL(0x3D, LONG("DATA"), 2);
    for (i = -1; i < 4; i++) note(CALL(0x5C, i, h, LONG(2), LONG(4)));
    note(CALL(0x5C, 0, 0, LONG(2), LONG(4)));
    note(CALL(0x5C, 0, 50, LONG(2), LONG(4)));
    note(CALL(0x5C, 0, h, LONG(2), LONG(4)));
    note(CALL(0x5C, 0, h, LONG(2), LONG(4)));
    note(CALL(0x5C, 1, h, LONG(3), LONG(4)));
    note(CALL(0x5C, 1, h, LONG(2), LONG(4)));
    note(CALL(0x3E, h));
    /* handles that are not open, and a file that is not there */
    note(CALL(0x5C, 0, 20, LONG(2), LONG(4)));
    note(CALL(0x1B, 20));
    note(CALL(0x1D, 'A', 20));
    note(CALL(0x1E, LONG("text"), 20));
    note(CALL(0x1C, LONG(bytes), 20));
    fill(0xEE);
    note(CALL(0x17, LONG("NOFILE"), LONG((unsigned long)bytes | 0x80000000), 18));
    text(bytes, 8);
    note(-3);
    /* _VERIFY, _VERIFYG, _FFLUSH_SET */
    note(dos(0x54, 0, 0));
    for (i = -1; i < 4; i++) {
        note(CALL(0x2E, i));
        note(dos(0x54, 0, 0));
    }
    note(CALL(0x2E, 0));
    for (i = -1; i < 4; i++) note(CALL(0x7A, i));
    note(CALL(0x7A, 1));
    note(-4);
    /* _FATCHK: how many runs, for a disk whose places are M0's. */
    for (i = 0; i < 6; i++) {
        static const char *const files[] = {"DATA", "NOFILE", "\\SUBX", "NUL", "D*", ""};
        fill(0xEE);
        h = CALL(0x17, LONG(files[i]), LONG(bytes));
        note(h);
        note(bytes[0] << 8 | bytes[1]);
        fill(0xEE);
        note(CALL(0x17, LONG(files[i]), LONG((unsigned long)bytes | 0x80000000), 18));
    }
    note(-5);
    /* _DRVXCHG: only the refusals and a drive with itself. */
    note(CALL(0x34, 0, 0));
    note(CALL(0x34, 1, 1));
    note(CALL(0x34, 1, 27));
    note(CALL(0x34, 40, 1));
}
#endif

#if PART == 3
static void line(int limit, long handle)
{
    fill(0xEE);
    bytes[0] = limit;
    note(CALL(0x1C, LONG(bytes), handle));
    text(bytes, 24);
}

static void part(void)
{
    static const char data[] = "one\r\ntwo\nthree\r\n\r\n\rfour\r\r\nlonger than the limit\r\nab\x1a" "cd\r\nzero\0z\r\nend";
    int i;
    long h, g;

    put("LINES", data, sizeof data - 1);
    h = CALL(0x3D, LONG("LINES"), 0);
    note(h);
    for (i = 0; i < 6; i++) note(CALL(0x1B, h));
    CALL(0x42, h, LONG(0), 0);
    for (i = 0; i < 20; i++) line(80, h);
    CALL(0x42, h, LONG(0), 0);
    for (i = 0; i < 14; i++) line(5, h);
    CALL(0x42, h, LONG(0), 0);
    line(0, h);
    line(1, h);
    line(2, h);
    line(255, h);
    CALL(0x42, h, LONG(0), 2);
    note(CALL(0x1B, h));
    note(CALL(0x1B, 60));
    note(CALL(0x1B, 200));
    line(8, 60);
    note(-1);
    /* writing: to a file open for reading, a new one, the screen, nothing */
    note(CALL(0x1D, 'A', h));
    note(CALL(0x1E, LONG("text"), h));
    CALL(0x3E, h);
    h = CALL(0x3C, LONG("OUT"), 0x20);
    note(CALL(0x1D, 'A', h));
    note(CALL(0x1D, 0x8142, h));
    note(CALL(0x1D, 0, h));
    note(CALL(0x1E, LONG("text\r\n"), h));
    note(CALL(0x1E, LONG(""), h));
    note(CALL(0x1B, h));
    CALL(0x42, h, LONG(0), 0);
    fill(0xEE);
    note(CALL(0x3F, h, LONG(bytes), LONG(40)));
    text(bytes, 16);
    CALL(0x3E, h);
    note(CALL(0x1D, 'B', 60));
    note(CALL(0x1E, LONG("text"), 60));
    note(CALL(0x1D, 'S', 1));
    note(CALL(0x1D, 0x82A0, 1));
    note(CALL(0x1E, LONG("screen\r\n"), 1));
    note(CALL(0x1E, LONG("screen\r\n"), 2));
    note(CALL(0x1D, 'S', 0));
    g = CALL(0x3D, LONG("NUL"), 2);
    note(CALL(0x1B, g));
    note(CALL(0x1D, 'S', g));
    note(CALL(0x1E, LONG("to nowhere"), g));
    line(20, g);
    note(-2);
    /* is anything ready */
    for (i = 0x10; i < 0x14; i++) {
        /* AUX for reading: the emulator says yes, M3 has nothing there */
        if (i != 0x12) note(dos(i, 0, 0));
    }
}
#endif

#if PART == 4
static void clock(long shown)
{
    note(shown);
}

static void part(void)
{
    static const unsigned short dates[] = {0x5C98, 0x0021, 0x0000, 0x0001, 0x0020, 0x005F, 0x005E, 0x005D, 0x285D, 0x285C, 0x01A1, 0x019F, 0xC79F, 0xC821, 0xFFFF, 0x5B9F, 0x5B7F, 0x5B7E, 0x5D9F};
    static const unsigned short times[] = {0x0000, 0x6000, 0xBF7D, 0xBF7E, 0xC000, 0x0780, 0x001E, 0x001D, 0xFFFF, 0x63A5};
    static const unsigned long longs[] = {0x000C2D1E, 0, 0x00173B3B, 0x00180000, 0x00003C00, 0x0000003C, 0x010C2D1E, 0xFFFFFFFF, 0x0017FF00, 0x000C2D1F};
    int i;

    clock(dos(0x2A, 0, 0));
    /* the seconds since the start are not those of M3 */
    clock(dos(0x2C, 0, 0) & 0xFFFFFF00);
    clock(dos(0x27, 0, 0) & 0xFFFFFF00);
    for (i = 0; i < 19; i++) {
        note(CALL(0x2B, dates[i]));
    }
    note(-1);
    for (i = 0; i < 10; i++) {
        note(CALL(0x2D, times[i]));
    }
    note(-2);
    for (i = 0; i < 10; i++) {
        note(CALL(0x28, LONG(longs[i])));
    }
}
#endif

#if PART == 5
static long shared(int how, const char *name, long at, void *buffer, long count)
{
    return CALL(0x55, how, LONG(name), LONG(at), LONG(buffer), LONG(count));
}

static void show(void)
{
    text(bytes, 24);
    fill(0xEE);
}

static void part(void)
{
    int i;
    unsigned long parent = me;

    fill(0xEE);
    note(CALL(0x55, 0, LONG("AREA")));
    note(shared(1, "AREA", 0, bytes, 4));
    note(shared(2, "AREA", 0, "0123456789abcdef", 16));
    note(CALL(0x55, 0, LONG("AREA")));
    note(CALL(0x55, 0, LONG("area")));
    note(CALL(0x55, 0, LONG("AREA2")));
    note(shared(1, "AREA", 0, bytes, 16));
    show();
    note(shared(1, "AREA", 10, bytes, 16));
    show();
    note(shared(1, "AREA", 16, bytes, 4));
    note(shared(1, "AREA", 17, bytes, 4));
    note(shared(1, "AREA", 0, bytes, 0));
    note(shared(2, "AREA", 4, "XYZ", 3));
    note(CALL(0x55, 0, LONG("AREA")));
    note(shared(2, "AREA", 14, "XYZW", 4));
    note(CALL(0x55, 0, LONG("AREA")));
    note(shared(2, "AREA", 30, "gap", 3));
    note(CALL(0x55, 0, LONG("AREA")));
    note(shared(1, "AREA", 0, bytes, 40));
    show();
    note(shared(2, "AREA", 5, "", 0));
    note(CALL(0x55, 0, LONG("AREA")));
    note(shared(2, "TWELVELETTER", 0, "a", 1));
    note(shared(2, "TWELVELETTERS", 0, "bb", 2));
    note(CALL(0x55, 0, LONG("TWELVELETTER")));
    note(CALL(0x55, 0, LONG("TWELVELETTE")));
    note(CALL(0x55, 0, LONG("TWELVELETTERS")));
    note(shared(2, "", 0, "q", 1));
    note(CALL(0x55, 0, LONG("")));
    note(-1);
    for (i = 3; i < 5; i++) {
        note(CALL(0x55, i, LONG("AREA"), LONG(0), LONG(parent + 16), LONG(4)));
        note(CALL(0x55, i, LONG("NONE"), LONG(0), LONG(parent + 16), LONG(4)));
    }
    note(CALL(0x55, 3, LONG("AREA"), LONG(0), LONG(parent), LONG(4)));
    note(shared(1, "AREA", 0, bytes, 4));
    note(shared(2, "AREA", 0, "hold", 4));
    note(CALL(0x55, 5, LONG("AREA")));
    note(CALL(0x55, 4, LONG("AREA"), LONG(0), LONG(parent), LONG(4)));
    note(CALL(0x55, 5, LONG("AREA")));
    note(CALL(0x55, 5, LONG("AREA")));
    note(CALL(0x55, 0, LONG("AREA")));
    note(CALL(0x55, 6, LONG("AREA")));
    note(CALL(0x55, 0xFFFF, LONG("AREA")));
    note(CALL(0x55, 5, LONG("TWELVELETTER")));
    note(-2);
    for (i = 0; i < 40; i++) {
        char name[4] = {'N', '0' + i / 10, '0' + i % 10, 0};
        note(shared(2, name, 0, table, 2000));
    }
}
#endif

#if PART == 6
static void where(const char *name, int length)
{
    int i;

    fill(0xEE);
    note(CALL(0x17, LONG(name), LONG(bytes)));
    text(bytes, 32);
    for (i = 0; i <= length; i += 2) {
        fill(0xEE);
        note(CALL(0x17, LONG(name), LONG((unsigned long)bytes | 0x80000000), i));
        text(bytes, 44);
    }
}

static void part(void)
{
    int i;
    long h, g, a, b;

    dos(0x1F, 0, 0);
    /* handles: the number first */
    put("DATA", "0123456789abcdef", 16);
    h = CALL(0x3D, LONG("DATA"), 0);
    for (i = -1; i < 8; i++) {
        g = CALL(0x2F, h, i);
        note(g);
        if (g >= 0) {
            fill(0xEE);
            note(CALL(0x44, 0, i));
            if (i == 0) {
                note(CALL(0x3F, 0, LONG(bytes), LONG(3)));
                text(bytes, 4);
            }
            note(CALL(0x2F, g, i));
            note(CALL(0x44, 0, i));
        }
    }
    for (i = 0; i < 12; i++) note(CALL(0x2F, i, 2));
    note(CALL(0x2F, 2, 2));
    note(CALL(0x2F, h, 0));
    note(CALL(0x3E, h));
    note(CALL(0x3F, 0, LONG(bytes), LONG(3)));
    note(CALL(0x2F, 0, 0));
    note(CALL(0x2F, h, 0));
    note(CALL(0x44, 0, 0));
    note(-1);
    CALL(0x0E, 1);
    put("ONE", table, 1000);
    put("TWO", table, 2048);
    put("THREE", table, 5000);
    put("EMPTY", table, 0);
    CALL(0x39, LONG("FOLDER"));
    a = CALL(0x3C, LONG("RUNA"), 0x20);
    b = CALL(0x3C, LONG("RUNB"), 0x20);
    for (i = 0; i < 4; i++) {
        CALL(0x40, a, LONG(table), LONG(1024));
        CALL(0x40, b, LONG(table), LONG(i == 1 ? 2048 : 1024));
    }
    CALL(0x40, b, LONG(table), LONG(1024));
    CALL(0x3E, a);
    CALL(0x3E, b);
    where("ONE", 20);
    where("TWO", 0);
    where("THREE", 0);
    where("EMPTY", 14);
    where("FOLDER", 0);
    where("\\", 0);
    where("RUNA", 44);
    where("RUNB", 0);
    where("NONE", 0);
    where("Z:NONE", 0);
}
#endif

#if PART == 7
static void type(const char *keys)
{
    static const char codes[] = "1234567890-^\\\b\tqwertyuiop@[\rasdfghjkl;:]zxcvbnm,./_ ";
    int i;

    CALL(0x0C, 0xFE, 0);
    for (; *keys; keys++) {
        for (i = 0; codes[i] && codes[i] != *keys; i++) {
        }
        __asm__ volatile("move.l %0,%%d1\n\tmoveq #5,%%d0\n\ttrap #15" : : "d"((long)i + 2) : "d0", "d1", "a0", "a1", "cc", "memory");
    }
}

static void part(void)
{
    int i;

    note(dos(0x10, 0, 0));
    type("abc\rde\r");
    for (i = 0; i < 5; i++) note(CALL(0x1B, 0));
    note(dos(0x10, 0, 0));
    type("abc\rde\r");
    fill(0xEE);
    bytes[0] = 20;
    note(CALL(0x1C, LONG(bytes), 0));
    text(bytes, 24);
    note(CALL(0x1B, 0));
    note(CALL(0x1B, 0));
    note(CALL(0x1B, 0));
    type("xyz\rhello\r");
    fill(0xEE);
    note(CALL(0x3F, 0, LONG(bytes), LONG(2)));
    text(bytes, 12);
    fill(0xEE);
    note(CALL(0x3F, 0, LONG(bytes), LONG(40)));
    text(bytes, 12);
    fill(0xEE);
    note(CALL(0x3F, 0, LONG(bytes), LONG(40)));
    text(bytes, 12);
    type("mn\bop\rq\r");
    fill(0xEE);
    note(CALL(0x3F, 0, LONG(bytes), LONG(40)));
    text(bytes, 12);
    note(CALL(0x1B, 0));
    note(CALL(0x1B, 0));
    /* what each of them shows: how far the cursor goes */
    CALL(0x23, 3, 3, 5);
    type("k\r");
    note(CALL(0x1B, 0));
    note(W32(0x974));
    note(CALL(0x1B, 0));
    note(W32(0x974));
    type("uvw\r");
    bytes[0] = 20;
    note(CALL(0x1C, LONG(bytes), 0));
    note(W32(0x974));
    type("uvw\r");
    note(CALL(0x3F, 0, LONG(bytes), LONG(40)));
    note(W32(0x974));
}
#endif

#if PART == 8
/* `_MAKETMP` with marks in the folder as well as in the name. */
static void part(void)
{
    static const char *const names[] = {"SUB?\\A", "SUB?\\A?", "SUB?/B?", "S?B\\A??", "NONE\\A?", "NONE\\A", "SUBD\\A?", "SUBD\\A?", "SUBD\\?", "?\\?", "SUBD\\A?.?", "Q:\\A?", "SUBD?\\", "SUBD\\", "SUBD\\A*?", "SUB?\\A*?", "SUB?\\..\\C?"};
    int i;
    long h;

    note(CALL(0x39, LONG("SUBD")));
    for (i = 0; i < sizeof names / sizeof *names; i++) {
        h = make(names[i], 0x20);
        if (h >= 0) CALL(0x3E, h);
    }
}
#endif

#if PART == 9
/* All digits of a name are one number, also those that were there before. */
static void part(void)
{
    static const char *const names[] = {
        "T?8.TMP", "V?9", "1?9", "D?.9", "F.8?", "E8.?", "J?K?", "C?D", "L8M?N", "G7", "H9", "I", "9?", "B?A8", "99", "P9?.99"
    };
    static const char *const there[] = {
        "90", "91", "92", "93", "94", "95", "96", "97", "98", "99", "B0A8", "B0A9", "E8.0", "E8.9", "P98.99"
    };
    int i, k;
    long h;

    CALL(0x39, LONG("\\NUM"));
    CALL(0x3B, LONG("\\NUM"));
    for (i = 0; i < 15; i++) {
        h = CALL(0x3C, LONG(there[i]), 0x20);
        CALL(0x3E, h);
    }
    for (i = 0; i < 16; i++) {
        for (k = 0; k < 3; k++) {
            h = make(names[i], 0x20);
            if (h >= 0) CALL(0x3E, h);
        }
    }
}
#endif

int main(void)
{
    me = dos(0x51, 0, 0) - 16;
    part();
    finish();
    return 0;
}
