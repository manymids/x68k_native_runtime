/* A fixed amount of text and drawing through IOCS, for the comparison of host
 * time between M0 and M3 (PERF-002). PART 1 is text on the console, PART 2 is
 * drawing on the graphic screen. The first _MKDIR is where the clock starts. */
#define MARKER 0x44524157 /* DRAW */
#define TABLE 4
#include "../exec/common.h"

static long iocs(long n, long a, long b, const void *text)
{
    register long d0 __asm__("d0") = n;
    register long d1 __asm__("d1") = a;
    register long d2 __asm__("d2") = b;
    register const void *a1 __asm__("a1") = text;

    __asm__ volatile("trap #15" : "+d"(d0), "+d"(d1), "+d"(d2), "+a"(a1) : : "a0", "a2", "cc", "memory");
    return d0;
}

#define DRAW(n, ...) iocs(n, 0, 0, (short[]){__VA_ARGS__})
#define HI(p) (short)((unsigned long)(p) >> 16), (short)(unsigned long)(p)

int main(void)
{
    int i;

    dos(0x20, (unsigned long[]){0}, 4);
#if PART == 2
    iocs(0x10, 12, 0, 0);
    iocs(0x90, 0, 0, 0);
#endif
    /* What the machine wrote as it started is not part of the work. */
    iocs(0x2A, 2, 0, 0);
    CALL(0x39, LONG("\\P"));
#if PART == 1
    for (i = 0; i < 400; i++) {
        iocs(0x21, 0, 0, "The quick brown fox jumps over the lazy dog 0123456789 \x8a\xbf\x8e\x9a\r\n");
        iocs(0x23, i % 60, i % 30, 0);
        iocs(0x20, 'A' + i % 26, 0, 0);
    }
#else
    for (i = 0; i < 100; i++) {
        DRAW(0xBA, i, i, 200 + i, 150 + i, i * 321);
        DRAW(0xB8, i, 5, 500 - i, 400 + i, i * 77, -1);
        DRAW(0xB9, 10 + i, 20, 400, 300 + i, i * 99, -1);
        DRAW(0xBB, 256, 256, 20 + i, i * 55, 0, 360, 256);
        DRAW(0xBD, 8 + i, 100 + i, HI("XNR \x8a\xbf\x8e\x9a"), 0x0202, i * 33, 0x0100);
    }
#endif
    note(i);
    finish();
}
