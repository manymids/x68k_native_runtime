/* T-HW-001: the screen written by the program itself, in a random order with
 * the calls of IOCS. Each part notes what it reads back every few accesses,
 * and at its end the whole of what it wrote. SEED picks another order. */
#define MARKER 0x44495243 /* DIRC */
#define TABLE 20000
#include "../exec/common.h"

#ifndef SEED
#define SEED 1
#endif
#ifndef EVERY
#define EVERY 20 /* accesses to one noted sum */
#endif
#define B(a) (*(volatile unsigned char *)(a))
#define W(a) (*(volatile unsigned short *)(a))
#define L(a) (*(volatile unsigned long *)(a))
#define TEXT 0xE00000UL
#define GRAPHIC 0xC00000UL
#define CRTC 0xE80000UL

static unsigned long seed = SEED, sum;

static unsigned long any(void)
{
    seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
    return seed;
}

static void add(unsigned long value) { sum = (sum << 7 | sum >> 25) ^ value; }
static void part(long number) { note(number); sum = 0; }
#if EVERY == 1 /* what each access was, too */
static unsigned long kind;
#define KIND(x) (kind = (x))
static void out(void) { note(kind); note(sum); }
#else
#define KIND(x) (x)
static void out(void) { note(sum); }
#endif

static void all(unsigned long from, unsigned long bytes)
{
    unsigned long at;
    for (at = from; at < from + bytes; at += 4) add(L(at));
    out();
}

static long iocs(int number, long d1, long d2, long d3, long d4, long d5, void *a1, void *a2)
{
    register long r0 __asm__("d0") = number, r1 __asm__("d1") = d1, r2 __asm__("d2") = d2, r3 __asm__("d3") = d3, r4 __asm__("d4") = d4, r5 __asm__("d5") = d5;
    register void *p __asm__("a1") = a1, *q __asm__("a2") = a2;
    __asm__ volatile("trap #15" : "+d"(r0), "+d"(r1), "+d"(r2), "+d"(r3), "+d"(r4), "+d"(r5), "+a"(p), "+a"(q) : : "a0", "cc", "memory");
    return r0;
}
#define IOCS1(n, a) iocs(n, a, 0, 0, 0, 0, 0, 0)

/* A byte, a word or a long word, or a word at a time as MOVEM and CLR do. */
static void store(unsigned long at, unsigned long value)
{
    switch (any() % 5) {
    case 0: B(at) = value; break;
    case 1: W(at & ~1UL) = value; break;
    case 2: L(at & ~1UL) = value; break;
    case 3: B(at) ^= value; break;
    default: W(at & ~1UL) |= value; break;
    }
}

static void fetch(unsigned long at)
{
    switch (any() % 3) {
    case 0: add(B(at)); break;
    case 1: add(W(at & ~1UL)); break;
    default: add(L(at & ~1UL)); break;
    }
}

static void text(int count)
{
    static const char *const words[] = {"direct", "\x8a\xbf\x8e\x9a", "A\r\nB", "\x1b[2;5HX", "\x1b[K", "\xb1\xb2"};
    static unsigned short box[5], got[2 + 40];
    int i;
    unsigned long at;

    for (i = 0; i < count; i++) {
        at = TEXT + (any() & 0x7FFFC & ~0x18000UL) + (any() & 3);
        switch (KIND(any() % 12)) {
        case 0: W(CRTC + 0x2A) = any() & 0x3FF; break;
        case 1: W(CRTC + 0x2E) = any(); break;
        case 2: B(CRTC + 0x2A + any() % 6) = any() & (any() % 2 ? 0xFF : 3); break;
        case 3: /* rows of four lines */
            W(CRTC + 0x2C) = any() & 0x7F7F; W(CRTC + 0x480) = 8;
            if (any() & 1) W(CRTC + 0x2C) = any() & 0x7F7F;
            W(CRTC + 0x480) = 0; break;
        case 4: iocs(0x21, 0, 0, 0, 0, 0, (void *)words[any() % 6], 0); break;
        case 5: iocs(0x23, any() % 60, any() % 20, 0, 0, 0, 0, 0); break;
        case 6: /* _TXRASCPY, _TCOLOR */
            if (any() & 1) iocs(0xDF, any() & 0x3F3F, 1 + any() % 8, any() & 0xF, 0, 0, 0, 0);
            else IOCS1(0x15, any() & 0xF);
            break;
        case 7: /* _TEXTPUT and _TEXTGET */
            box[0] = 16; box[1] = 8; box[2] = any(); box[3] = any(); box[4] = any();
            iocs(0x1B, any() % 700, any() % 400, 0, 0, 0, box, 0);
            got[0] = 24; got[1] = 4;
            iocs(0x1A, any() % 700, any() % 400, 0, 0, 0, got, 0);
            add(got[2]); add(got[7]);
            break;
        default: store(at, any()); fetch(at); fetch(TEXT + (any() & 0x67FFC)); break;
        }
        if (i % EVERY == 0) { add(L(CRTC + 0x28)); add(W(CRTC + 0x2C)); out(); }
    }
    W(CRTC + 0x2A) = 0x33;
    all(TEXT, 0x80000);
}

static void graphic(int mode, int count)
{
    static const unsigned long sizes[] = {0x200000, 0x100000, 0x80000, 0x200000};
    unsigned long size;
    short word[6];
    int i;

    IOCS1(0x10, mode); IOCS1(0x90, 0);
    size = sizes[mode < 4 ? 3 : (mode - 4) / 4];
    for (i = 0; i < count; i++) {
        unsigned long at = GRAPHIC + any() % size;
        at &= ~2UL;
        switch (KIND(any() % 10)) {
        case 0: word[0] = any() % 256; word[1] = any() % 256; word[2] = any(); iocs(0xB6, 0, 0, 0, 0, 0, word, 0); break;
        case 1: word[0] = any() % 256; word[1] = any() % 256; word[2] = 0; iocs(0xB7, 0, 0, 0, 0, 0, word, 0); add((unsigned short)word[2]); break;
        case 2: IOCS1(0xB1, any() % (mode < 4 ? 1 : mode < 8 ? 4 : mode < 12 ? 2 : 1)); break;
        case 3: word[0] = any() % 256; word[1] = any() % 256; word[2] = any() % 256; word[3] = any() % 256; word[4] = any(); word[5] = any();
            iocs(any() & 1 ? 0xB8 : 0xBA, 0, 0, 0, 0, 0, word, 0); break;
        case 4: W(CRTC + 0x18 + any() % 8 * 2) = any() & 0x1FF; break;
        default: store(at, any()); fetch(at); fetch(GRAPHIC + (any() % size & ~2UL)); break;
        }
        if (i % EVERY == 0) out();
    }
    all(GRAPHIC, 0x2000);
    all(GRAPHIC + size - 0x2000, 0x2000);
}

static void colours(int count)
{
    int i;

    for (i = 0; i < count; i++) {
        unsigned long at;
        switch (KIND(any() % 10)) {
        case 0: add(iocs(0x13, any() & 15, any() & 1 ? -1 : (long)(any() & 0xFFFF), 0, 0, 0, 0, 0)); break;
        case 1: add(iocs(0x14, any() & 15, any() & 1 ? -1 : (long)(any() & 0xFFFF), 0, 0, 0, 0, 0)); break;
        case 2: add(iocs(0x94, any() & 255, any() & 1 ? -1 : (long)(any() & 0xFFFF), 0, 0, 0, 0, 0)); break;
        case 3: at = 0xE82400 + (any() % 3 << 8) + (any() & 1); store(at, any()); fetch(at & ~3UL); break;
        default: at = 0xE82000 + any() % 0x3FC; store(at, any()); fetch(at); fetch(0xE82000 + any() % 0x3FC); break;
        }
        if (i % EVERY == 0) out();
    }
    all(0xE82000, 0x400);
}

static void sprites(int count)
{
    int i;

    IOCS1(0x10, 6);
    add(IOCS1(0xC0, 0)); out();
    for (i = 0; i < count; i++) {
        static unsigned char shape[128];
        unsigned long at;
        switch (KIND(any() % 12)) {
        case 0: iocs(0xC6, any() & 127, any() & 1023, any() & 1023, any() & 0xCFFF, any() & 3, 0, 0); break;
        case 1: { /* _SP_REGGT answers in registers */
            long number = any() & 127;
            register long d0 __asm__("d0") = 0xC7, d1 __asm__("d1") = number, d2 __asm__("d2"), d3 __asm__("d3"), d4 __asm__("d4"), d5 __asm__("d5");
            __asm__ volatile("trap #15" : "+d"(d0), "+d"(d1), "=d"(d2), "=d"(d3), "=d"(d4), "=d"(d5) : : "a0", "a1", "a2", "cc", "memory");
            add(d0); add(d2); add(d3); add(d4); add(d5); break; }
        case 2: iocs(0xC2, any() & 255, any() & 1, 0, 0, 0, table, 0); break;
        case 3: iocs(0xC4, any() & 255, any() & 1, 0, 0, 0, shape, 0); add(L(shape + (any() & 124))); break;
        case 4: iocs(0xC8, any() & 1, any() & 511, any() & 511, 0, 0, 0, 0); break;
        case 5: add(iocs(0xCD, any() & 1, any() & 63, any() & 63, 0, 0, 0, 0)); break;
        case 6: iocs(0xCE, any() & 1, any() & 63, any() & 63, any() & 0xCFFF, 0, 0, 0); break;
        case 7: add(iocs(0xCF, any() & 15, 1 + any() % 15, any() & 1 ? -1 : (long)(any() & 0xFFFF), 0, 0, 0, 0)); break;
        case 8: at = 0xEB0800 + any() % 10; store(at, any()); fetch(0xEB0800 + (any() & 6)); break;
        case 9: at = 0xEB0000 + any() % 0x3FC; store(at, any()); fetch(at); break;
        default: at = 0xEB8000 + any() % 0x7FFC; store(at, any()); fetch(at); fetch(0xEB8000 + any() % 0x7FFC); break;
        }
        if (i % EVERY == 0) out();
    }
    all(0xEB0000, 0x400); all(0xEB0800, 0x10); all(0xEB8000, 0x8000);
}

int main(void)
{
    static const signed char modes[] = {0, 4, 8, 12, 15, 5, 16, 9};
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    for (i = 0; i < 32; i++) table[TABLE - 32 + i] = any();
    IOCS1(0x81, 0);
    part(0x53540001); IOCS1(0x10, 16); text(1500);
    IOCS1(0x10, 16);
    part(0x53540002);
    for (i = 0; i < 8; i++) if (modes[i] < 16) { part(0x47000000 + modes[i]); graphic(modes[i], 400); }
    part(0x53540003); IOCS1(0x10, 16); colours(800);
    part(0x53540004); sprites(1200);
    IOCS1(0x10, 16);
    finish();
    return 0;
}
