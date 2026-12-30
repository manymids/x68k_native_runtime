/* The IOCS calls for memory, DMA and sound: $60-$6F and $80-$8F (IOCS-004).
   What they return, what they leave in the registers, in the chips and in
   memory. The same file runs on M0 and on M3. $FE4 holds the address of the
   table, $FE8 its length, and $FE0 gets `CALL`. */
#define MARKER 0x43414C4C
#define TABLE 8000
#include "../exec/common.h"

#define B(at) (*(volatile unsigned char *)(at))
#define W(at) (*(volatile unsigned short *)(at))
#define L(at) (*(volatile unsigned long *)(at))
#define CH2 0xE84080
#define CH3 0xE840C0
#define IRQ __attribute__((interrupt_handler))

static unsigned long r[5]; /* D0 D1 D2 A1 A2 */
static unsigned char from[256] __attribute__((aligned(4))), to[256] __attribute__((aligned(4)));
static unsigned char chain[64] __attribute__((aligned(4)));
static unsigned char big[2][0x11000] __attribute__((aligned(4)));
static volatile int count[6];

static void iocs(int number, unsigned long d1, unsigned long d2, const void *a1, const void *a2)
{
    r[0] = 0xABCDEF00 | number;
    r[1] = d1;
    r[2] = d2;
    r[3] = (unsigned long)a1;
    r[4] = (unsigned long)a2;
    __asm__ volatile("movem.l (%0),%%d0-%%d2/%%a1-%%a2\n\t"
                     "move.l %0,-(%%sp)\n\ttrap #15\n\tmove.l (%%sp)+,%0\n\t"
                     "movem.l %%d0-%%d2/%%a1-%%a2,(%0)"
                     : : "a"(r) : "d0", "d1", "d2", "a1", "a2", "cc", "memory");
}

/* An address as its distance from a place of this program. */
static unsigned long place(unsigned long at)
{
    unsigned long base = (unsigned long)from;

    return at > base - 0x40000 && at < base + 0x40000 ? at - base + 0x1000000 : at;
}

static void results(void)
{
    note(r[0]); note(r[1]); note(r[2]); note(place(r[3])); note(place(r[4]));
}

static unsigned long hash(const unsigned char *at, long n)
{
    unsigned long sum = 0;

    while (n--) sum = (sum << 5 | sum >> 27) ^ *at++;
    return sum;
}

/* The two large areas, in steps of a long. */
static void fill(void)
{
    unsigned long *a = (unsigned long *)big[0], *b = (unsigned long *)big[1], n, v = 0x01234567;

    for (n = 0; n < 0x11000 / 4; n++) { a[n] = v; b[n] = 0x11111111; v += 0x0B0D1113; }
}

static void sums(void)
{
    int k;

    for (k = 0; k < 2; k++) {
        const unsigned long *at = (const unsigned long *)big[k], *end = at + 0x11000 / 4;
        unsigned long sum = 0;

        while (at != end) sum = (sum << 5 | sum >> 27) ^ *at++;
        note(sum);
    }
}

static void clean(void)
{
    int i;

    for (i = 0; i < 256; i++) { from[i] = i * 7 + 1; to[i] = 0xEE; }
}

static void channel(unsigned long ch)
{
    note((unsigned long)B(ch) << 24 | (unsigned long)B(ch + 1) << 16 | (unsigned long)B(ch + 7) << 8 | B(ch + 4));
    note((unsigned long)B(ch + 5) << 24 | (unsigned long)B(ch + 6) << 16 | (unsigned long)B(ch + 41) << 8 | B(ch + 49));
    note((unsigned long)W(ch + 10) << 16 | W(ch + 26));
    note(place(L(ch + 12))); note(place(L(ch + 20))); note(place(L(ch + 28)));
}

static void memory(void)
{
    int i;

    for (i = 0x82; i <= 0x89; i++) {
        int k;

        for (k = 0; k < 4; k++) {
            static const unsigned long d1[] = {0x12345678, 0, 1, 9};

            clean();
            /* $85 and $89 take a length in D1 */
            iocs(i, k == 0 && (i == 0x85 || i == 0x89) ? 6 : d1[k], 0x89ABCDEF, from + 8, to + 8);
            results(); note(hash(from, 256)); note(hash(to, 256));
        }
    }
    iocs(0x8D, 0, 0, from, to); results();
    iocs(0x81, 0, 0, 0, to); note(r[0] != 0);
    iocs(0x81, 0, 0, 0, to); note(r[0]);
}

static void moves(void)
{
    static const long sizes[] = {0, 1, 3, 100, 0xFEFF, 0xFF00, 0xFF01, 0x10000, 0x10800};
    int i, k, link;

    for (i = 0; i < 9; i++)
        for (k = 0; k < 4; k++) {
            static const unsigned char modes[] = {0x05, 0x85, 0x01, 0x04};

            if (i > 3 && k > 1) continue;
            clean();
            fill();
            iocs(0x8A, 0xAA00 | modes[k], sizes[i], big[0], big[1]);
            results(); channel(CH2);
            sums();
            iocs(0x8D, 0, 0, from, to); note(r[0]);
        }
    /* long ones that go down, or stay */
    for (i = 0; i < 6; i++) {
        static const unsigned char modes[] = {0x0A, 0x00, 0x8A, 0x09, 0x06, 0x11};

        fill();
        iocs(0x8A, modes[i], 0x10010, big[0] + (modes[i] & 8 ? 0x10800 : 0), big[1] + (modes[i] & 2 ? 0x10800 : 0));
        results(); channel(CH2);
        sums();
    }
    for (i = 0; i < 256; i += 17) {
        clean();
        iocs(0x8A, i, 5, from + 100, to + 100);
        results(); channel(CH2); note(hash(from, 256)); note(hash(to, 256));
        iocs(0x8D, 0, 0, from, to); note(r[0]);
    }
    for (link = 0; link < 2; link++) {
        int step = link ? 10 : 6;

        clean();
        for (i = 0; i < 3; i++) {
            L(chain + i * step) = (unsigned long)from + 20 * i;
            W(chain + i * step + 4) = 7 + i;
            if (link) L(chain + i * step + 6) = i == 2 ? 0 : (unsigned long)chain + (i + 1) * step;
        }
        iocs(0x8B + link, 0x05, 3, chain, to);
        results(); channel(CH2); note(hash(to, 256));
        iocs(0x8D, 0, 0, from, to); note(r[0]);
        iocs(0x8B + link, 0x85, 3, chain, to);
        results(); channel(CH2); note(hash(from, 256));
    }
}

static void quiet(void)
{
    long n;

    for (n = 0; n < 900000; n++) {
        iocs(0x66, 0, 0, 0, 0);
        if (!r[0]) return;
    }
    note(0xDEAD);
}

static void samples(void)
{
    static const unsigned short how[] = {0x0403, 0x0003, 0x0101, 0x0202, 0x0300, 0x0503, 0x0703, 0x04FF, 0x0803};
    int i, link;

    quiet();
    note(B(0xE92001)); note(B(0xE9A005));
    for (i = 0; i < 9; i++) {
        iocs(0x60, 0x77770000 | how[i], 300, from, to);
        results();
        iocs(0x66, 0, 0, from, to); results();
        note(B(CH3 + 5)); note(B(CH3 + 6)); note(B(CH3 + 4)); note(B(CH3 + 7));
        note(B(0xE92001)); note(B(0xE9A005) & 0x0F);
        note(B(0xC32)); note(B(0x9DA));
        quiet();
        note(B(0xC32));
        channel(CH3); note(B(0xE92001)); note(B(0xE9A005) & 0x0F);
    }
    /* a second one waits for the first; a stop, a rest, an end */
    iocs(0x60, 0x0403, 1000, from, to);
    iocs(0x60, 0x0403, 200, from, to); results();
    iocs(0x67, 1, 0, 0, 0); results(); note(B(CH3 + 7)); note(B(0xE92001));
    iocs(0x66, 0, 0, 0, 0); note(r[0]);
    iocs(0x67, 2, 0, 0, 0); results(); note(B(CH3 + 7)); note(B(0xE92001));
    quiet();
    iocs(0x60, 0x0403, 5000, from, to);
    iocs(0x67, 0, 0, 0, 0); results(); note(B(CH3)); note(B(CH3 + 1)); note(B(CH3 + 7)); note(B(0xE92001));
    iocs(0x66, 0, 0, 0, 0); note(r[0]);
    for (i = 0; i < 5; i++) { iocs(0x67, i, 0, 0, 0); note(r[0]); }
    iocs(0x67, 0, 0, 0, 0);
    for (i = 0; i < 9; i++) {
        iocs(0x60, i << 8 | 3, 3000, from, to); note(r[0]); note(B(0x9DA));
        iocs(0x67, 0, 0, 0, 0); note(B(0xE9A005)); note(B(0xC32)); note(B(0x9DA)); note(B(0xE92001));
    }
    /* nothing, and more than one block */
    iocs(0x60, 0x0403, 0, from, to); results(); quiet(); channel(CH3);
    iocs(0x60, 0x0403, 0x10800, big[0], to); results(); note(B(CH3 + 5)); quiet();
    note(W(CH3 + 10)); note(place(L(CH3 + 12)));
    iocs(0x60, 0x0403, 0xFF00, big[0], to); results(); quiet(); channel(CH3);
    for (link = 0; link < 2; link++) {
        int step = link ? 10 : 6;

        for (i = 0; i < 3; i++) {
            L(chain + i * step) = (unsigned long)from + 20 * i;
            W(chain + i * step + 4) = 70 + i;
            if (link) L(chain + i * step + 6) = i == 2 ? 0 : (unsigned long)chain + (i + 1) * step;
        }
        iocs(link ? 0x64 : 0x62, 0x0403, 3, chain, to);
        results();
        iocs(0x66, 0, 0, from, to); note(r[0]); note(B(CH3 + 5));
        quiet(); channel(CH3);
    }
}

static void chip(int reg, int value)
{
    iocs(0x68, reg, value, 0, 0);
}

IRQ static void opm_irq(void)
{
    count[0]++;
    while (B(0xE90003) & 0x80) ;
    B(0xE90001) = 0x14;
    while (B(0xE90003) & 0x80) ;
    B(0xE90003) = 0x3F;
}
IRQ static void timer_irq(void) { count[1]++; }
IRQ static void display_irq(void) { count[2]++; }
IRQ static void raster_irq(void) { count[3]++; }
IRQ static void hsync_irq(void) { count[4]++; }
IRQ static void printer_irq(void) { count[5]++; }

static void mfp(void)
{
    note((unsigned long)(B(0xE88007) & 0xE7) << 24 | (unsigned long)B(0xE88009) << 16 | (unsigned long)(B(0xE88013) & 0xE7) << 8 | B(0xE88015));
    note((unsigned long)B(0xE88003) << 24 | (unsigned long)B(0xE88019) << 16 | (unsigned long)B(0xE8801B) << 8 | B(0xE8801D));
}

static void hooks(void)
{
    static const struct { void (*handler)(void); int vector; unsigned short how; } hook[] = {
        {opm_irq, 0x43, 0}, {timer_irq, 0x44, 0x0764}, {display_irq, 0x4D, 0x0001},
        {raster_irq, 0x4E, 200}, {hsync_irq, 0x4F, 0}, {printer_irq, 0x63, 0}};
    int i, k;

    iocs(0x69, 0, 0, from, to); results();
    chip(0x12, 0xF0); results(); chip(0x10, 0xF0); chip(0x11, 0);
    chip(0x14, 0x2A);
    for (i = 0; i < 20000 && !B(0xE90003); i++) ;
    iocs(0x69, 0, 0, from, to); results();
    chip(0x14, 0x30);
    chip(0x1B, 0x82); note(r[0]); note(B(0x9DA)); chip(0x1B, 0xC1); note(r[0]); note(B(0x9DA));
    chip(0x112, 0x3F0); note(r[0]); chip(0x1B, 0); note(B(0x9DA));
    mfp();
    for (i = 0; i < 6; i++) {
        long n;
        int before;

        for (k = 0; k < 6; k++) count[k] = 0;
        iocs(0x6A + i, 0x55550000 | hook[i].how, 0x1234, hook[i].handler, to);
        note(r[0]); note(r[1]); note(r[2]); note(place(r[3]) == place((unsigned long)hook[i].handler));
        note(L(hook[i].vector * 4) == (unsigned long)hook[i].handler);
        mfp();
        if (i == 5) { note(B(0xE9C001) & 0x0F); }
        if (i == 0) { chip(0x14, 0x3F); }
        before = 0;
        for (n = 0; n < 120000 && count[i] < 3; n++) before++;
        note(count[i] >= 3);
        /* a second one is refused while the first is there */
        iocs(0x6A + i, hook[i].how, 0, hook[i].handler, to);
        note(place(r[0]) == place((unsigned long)hook[i].handler) ? 1 : r[0]);
        iocs(0x6A + i, 0x1234, 0, 0, to);
        note(place(r[0]) == place((unsigned long)hook[i].handler) ? 1 : r[0]);
        note(r[1]);
        note(L(hook[i].vector * 4) == (unsigned long)hook[i].handler);
        if (i == 0) chip(0x14, 0x30);
        mfp();
        iocs(0x6A + i, 0, 0, 0, to); note(r[0] & 0xFF000000 ? 2 : r[0] ? 1 : 0);
    }
    /* the counts of the timer and of the display */
    for (i = 0; i < 9; i++) {
        iocs(0x6B, i << 8 | 50, 0, timer_irq, to); note(r[0]); mfp();
        iocs(0x6B, 0, 0, 0, to);
    }
    for (i = 0; i < 4; i++) {
        iocs(0x6C, i << 8 | 2, 0, display_irq, to); note(r[0]); mfp(); note(B(0xE8801F) <= 2);
        iocs(0x6C, 0, 0, 0, to);
    }
}

/* From user mode and back again, on a stack of its own. */
static unsigned long seen[9];
static unsigned char user[1024] __attribute__((aligned(4)));
#define SUPER "move.l #0xABCDEF81,%%d0\n\ttrap #15\n\t"
__attribute__((noinline)) static void modes(void)
{
    int i;

    __asm__ volatile(
        "movem.l %%d2-%%d7/%%a2-%%a6,-(%%sp)\n\tlea %0,%%a5\n\t"
        "lea %1,%%a3\n\tlea 1000(%%a3),%%a3\n\tmove.l %%a3,%%usp\n\tmove.l %%sp,%%a4\n\t"
        "andi #0xDFFF,%%sr\n\tlea 0,%%a1\n\t" SUPER
        "sub.l %%a4,%%d0\n\tmove.l %%d0,(%%a5)\n\tmove.w %%sr,%%d1\n\tandi.w #0xFF00,%%d1\n\tmove.w %%d1,6(%%a5)\n\t"
        "move.l %%sp,%%d1\n\tsub.l %%a3,%%d1\n\tmove.l %%d1,8(%%a5)\n\t"
        "move.l %%a4,%%a1\n\t" SUPER
        "move.l %%d0,12(%%a5)\n\tmove.w %%sr,%%d1\n\tandi.w #0xFF00,%%d1\n\tmove.w %%d1,18(%%a5)\n\t"
        "move.l %%sp,%%d1\n\tsub.l %%a3,%%d1\n\tmove.l %%d1,20(%%a5)\n\tsub.l %%a4,%%a1\n\tmove.l %%a1,24(%%a5)\n\t"
        "lea 0,%%a1\n\t" SUPER
        "sub.l %%a4,%%d0\n\tmove.l %%d0,28(%%a5)\n\t"
        "lea 0,%%a1\n\t" SUPER
        "move.l %%d0,32(%%a5)\n\t"
        "move.l %%a4,%%sp\n\tmovem.l (%%sp)+,%%d2-%%d7/%%a2-%%a6"
        : : "m"(seen), "m"(user) : "d0", "d1", "a0", "a1", "cc", "memory");
    for (i = 0; i < 9; i++) note(seen[i]);
}

/* _JOYGET with nothing held. */
static void sticks(void)
{
    static const unsigned long ports[] = {0, 1, 2, 3, 255, 256, 0x10000, 0x10001, 0xFFFFFFFF};
    int i, k;

    for (i = 0; i < 9; i++) {
        iocs(0x3B, ports[i], 0x12345678, (void *)0x111, (void *)0x222);
        for (k = 0; k < 5; k++) note(r[k]);
    }
    note(B(0xE9A001)); note(B(0xE9A003)); note(B(0xE9A005));
}

int main(void)
{

    note(0x53540001); memory();
    note(0x53540002); moves();
    note(0x53540003); samples();
    note(0x53540004); hooks();
    note(0x53540005); modes();
    note(0x53540006); sticks();
    finish();
    return 0;
}
