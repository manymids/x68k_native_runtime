/* The calls that SX-WINDOW 3.10 needs (W6.5). PART 1 is the alarm, IOCS $5D
   to $5F; 2 the routine for what the mouse sends, IOCS $36, moved by the host
   when the number at $FEC grows (mouse.txt); 3 DOS _GET_FCB_ADR and _KNJCTRL,
   without a Japanese input program; 4 how often the mouse is looked after, with
   the left button down all the time (held.txt); 5 whether
   the small narrow characters stand one after another; 6 a routine that takes
   longer than the mouse needs for the next packet; 7 _GET_FCB_ADR of the device
   in ../driver/chr.sys. $FE0 gets SXWn. */
#define MARKER (0x53585730 + PART)
#define TABLE 3000
#include "../exec/common.h"
#define W16(a) (*(volatile unsigned short *)(a))
#define B8(a) (*(volatile unsigned char *)(a))
static long r1, r2, ra1, mine = -2;
static long iocs(long n, long a, long b, long c)
{
    register long d0 asm("d0") = n; register long d1 asm("d1") = a; register long d2 asm("d2") = b; register long a1 asm("a1") = c;
    asm volatile("trap #15" : "+d"(d0), "+d"(d1), "+d"(d2), "+a"(a1) : : "a0", "a2", "cc", "memory");
    r1 = d1; r2 = d2; ra1 = a1; return d0;
}
static void all(long d0) { note(d0); note(r1 == mine ? 1 : r1); note(r2); note(ra1); }
#if PART == 6
volatile long count, depth, deepest;
extern void slow(void);
asm("slow: addq.l #1,count\n addq.l #1,depth\n move.l depth,%d0\n cmp.l deepest,%d0\n ble.s 1f\n move.l %d0,deepest\n1: move.l #20000,%d0\n2: subq.l #1,%d0\n bne.s 2b\n subq.l #1,depth\n rts\n");
#elif PART % 2 == 0
volatile long hits, hook_sr, old, level; volatile unsigned long at, last, news, got[6];
void took(unsigned char *packet, long sr) {
    /* Only what changed: how many alike come before it is a matter of time. */
    unsigned long now = packet[0] << 24 | packet[1] << 16 | packet[2] << 8;
    if (now != last && news < 6) got[news++] = now;
    last = now; at = (unsigned long)packet; hook_sr = sr;
    hits++;
}
asm("hook: movem.l %d0-%d2/%a0-%a2,-(%sp)\n moveq #0,%d0\n move.w %sr,%d0\n move.l %d0,-(%sp)\n move.l %a1,-(%sp)\n jsr took\n addq.l #8,%sp\n movem.l (%sp)+,%d0-%d2/%a0-%a2\n rts\n"
    "chain: movem.l %d0-%d2/%a0-%a2,-(%sp)\n moveq #0,%d0\n move.w %sr,%d0\n move.l %d0,-(%sp)\n move.l %a1,-(%sp)\n jsr took\n addq.l #8,%sp\n movem.l (%sp)+,%d0-%d2/%a0-%a2\n move.l old,-(%sp)\n rts\n");
extern void hook(void), chain(void);
static void frames(int n) { while (n--) { while (!(B8(0xE88001) & 0x10)); while (B8(0xE88001) & 0x10); } }
static void state(int step) { int i;
    note(0xAA000000 | step); note(W32(0x938) == old ? 0 : 1); note(W16(0x9B2)); note(W16(0x9B4) ); note(hits != 0);
    note(iocs(0x75, 0, 0, 0)); note(iocs(0x74, 0, 0, 0)); note(hook_sr); note(at);
    for (i = 0; i < 6; i++) note(got[i]); hits = 0; news = 0; for (i = 0; i < 6; i++) got[i] = 0; }
#endif
int main(void)
{
    long i, s = CALL(0x20, LONG(0));
    W32(0xFE4) = (unsigned long)table; W32(0xFE8) = sizeof table;
#if PART == 1
    static const long modes[] = {2, 0, 2, 1, 2, 0, 3, 1, -1, 0x100, 2, 0x101, 2, 0x102, 0x10000, 2, 0x10001, 2};
    static const long sets[][3] = {{0x02251530, 10, 0x12345678}, {-1, 1, 0}, {0x0FFF0700, 0, -1}, {0, 1440, 0xFC0000}, {0xFFFF2359, -1, 5}};
    /* Nothing of what the SRAM had before. */
    iocs(0x5E, 0x02251530, 10, 0x12345678);
    for (i = 0; i < sizeof modes / 4; i++) { all(iocs(0x5D, modes[i], 0x22222222, 0x111110)); note(B8(0xED0026)); }
    all(iocs(0x5F, 0x11111111, 0x22222222, 0x111110));
    for (i = 0; i < 5; i++) { all(iocs(0x5E, sets[i][0], sets[i][1], sets[i][2])); all(iocs(0x5F, 0x11111111, 0x22222222, 0x111110));
        note(B8(0xED0026)); note(iocs(0x5D, 2, 0, 0)); note(W32(0xED0014)); note(W32(0xED001E)); note(W32(0xED0022)); }
#elif PART == 2
    mine = (long)hook; old = W32(0x938); iocs(0x70, 0, 0, 0); all(iocs(0x36, 0, 0x22222222, 0x111110)); state(0);
    W32(0xFEC) = 1; frames(40); state(1);
    all(iocs(0x36, (long)hook, 1, 0)); W32(0xFEC) = 2; frames(40); state(2);
    mine = (long)chain; all(iocs(0x36, (long)chain, 1, 0)); W32(0xFEC) = 3; frames(40); state(3);
    all(iocs(0x36, (long)chain, 3, 0)); W32(0xFEC) = 4; frames(60); state(4);
    all(iocs(0x36, 0, 0, 0)); W32(0xFEC) = 5; frames(40); state(5);
#elif PART == 4
    { static const long every[] = {1, 2, 3, 4, 5, 8, 16, 0x10002};
      iocs(0x70, 0, 0, 0); iocs(0x36, (long)hook, 1, 0);
      W32(0xFEC) = 1; frames(30);
      for (i = 0; i < 8; i++) { long c; iocs(0x36, (long)hook, every[i], 0); frames(2); hits = 32; c = iocs(0x7F, 0, 0, 0);
        while (iocs(0x7F, 0, 0, 0) < c + 400); note(every[i]); note((hits - 30) / 5); note(W16(0x9B2)); }
      W16(0x9B2) = 2; W16(0x9B4) = 2; frames(2); hits = 32; i = iocs(0x7F, 0, 0, 0); while (iocs(0x7F, 0, 0, 0) < i + 400); note((hits - 30) / 5);
      iocs(0x36, (long)hook, 0, 0); frames(2); hits = 32; i = iocs(0x7F, 0, 0, 0); while (iocs(0x7F, 0, 0, 0) < i + 400); note(hits - 32); note(W16(0x9B4) > 1000);
      iocs(0x36, 0, 0, 0); }
#elif PART == 6
    { long a, n; iocs(0x70, 0, 0, 0); iocs(0x36, (long)slow, 1, 0);
      for (n = 0; n < 2; n++) { a = iocs(0x7F, 0, 0, 0); while (iocs(0x7F, 0, 0, 0) < a + 200); note(count > 10); }
      note(deepest); note(W32(0x938) == (long)slow); note(W16(0x9B2)); iocs(0x36, 0, 0, 0); a = iocs(0x7F, 0, 0, 0); while (iocs(0x7F, 0, 0, 0) < a + 20); note(B8(0xBBF) & 0x80); note(depth); }
#elif PART == 7
    { long v = CALL(0x7C, CALL(0x3D, LONG("XNRCHAR"), 2)), w;
      note(W16(v)); note(W32(v + 6)); note(B8(v + 14)); for (w = 0x24; w < 0x38; w += 4) note(W32(v + w)); }
#elif PART == 5
    long first = iocs(0x16, 0, 6, 0);
    for (i = 0; i < 256; i++) { long at = iocs(0x16, i, 6, 0); note(at - first); note(r1); note(r2); }
#else
    unsigned long h, w; long v;
    note(CALL(0x3C, LONG("AB.DAT"), 0x20)); note(CALL(0x40, 5, LONG("0123456789"), LONG(10))); CALL(0x3E, 5); note(CALL(0x3D, LONG("AB.DAT"), 2)); note(CALL(0x3D, LONG("AB.DAT"), 0)); note(CALL(0x3F, 6, LONG((long)table + 2900), LONG(4))); note(CALL(0x45, 6)); note(CALL(0x3D, LONG("NUL"), 1));
    for (h = 0; h < 12; h++) { v = CALL(0x7C, h); note(0xBB000000 | h); note(v < 0 ? v : 1); note(CALL(0xAC, h) == v);
        /* Not what only the OS knows: the header, the clusters, the time. */
        if (v > 0) { note(W16(v)); note(W32(v + 6)); note(B8(v + 14)); for (w = 0x24; w < 0x38; w += 4) note(W32(v + w)); note(W16(v + 0x38)); note(h > 4 ? W32(v + 0x40) : 0); } }
    { long f = CALL(0x3C, LONG("LONGNAMEXYZQ.ABC"), 0x20); v = CALL(0x7C, f); for (h = 0x24; h < 0x3A; h += 2) note(W16(v + h)); CALL(0x3E, f); }
    /* The mark of a file that was written. */
    v = CALL(0x7C, 5); note(B8(v + 1)); note(CALL(0x40, 5, LONG("xy"), LONG(2))); v = CALL(0x7C, 5); note(B8(v + 1)); note(W32(v + 6)); note(W32(v + 0x40));
    note(CALL(0x7C, 0xFFFF)); note(CALL(0x7C, 95)); note(CALL(0x7C, 96)); note(CALL(0x7C, 0x100));
    v = CALL(0x7C, 0); for (h = 1; h < 10; h++) { long t = CALL(0x7C, h); note(t < 0 ? t : t == v); v = t; }
    { static const unsigned long k[][2] = {{1, 0}, {0, 0}, {1, 1}, {2, 0}, {3, 0}, {4, 0}, {5, 0}, {6, 0}, {7, 0}, {8, 0}, {99, 0}, {-1, 0}};
      for (h = 0; h < 12; h++) { note(0xCC000000 | h); note(CALL(0x22, LONG(k[h][0]), LONG(k[h][1]))); } }
#endif
    CALL(0x20, LONG(s)); W32(0xfe8) = (unsigned long)next - (unsigned long)table; W32(0xfe0) = MARKER; for (;;);
}
