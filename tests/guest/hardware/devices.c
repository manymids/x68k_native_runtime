/* The DMA controller, the sound chips, the MIDI board and the interrupts of
   the CRTC, reached by their registers (T-HW-001, T-HW-002). The same file
   runs on M0 and on M3. $FE4 holds the address of the table, $FE8 its length,
   and $FE0 gets `HARD`. */
#define MARKER 0x48415244
#define TABLE 6000
#include "../exec/common.h"

#define B(at) (*(volatile unsigned char *)(at))
#define W(at) (*(volatile unsigned short *)(at))
#define L(at) (*(volatile unsigned long *)(at))
#define CH2 0xE84080
#define CH3 0xE840C0
#define IRQ __attribute__((interrupt_handler))

static unsigned char from[64] __attribute__((aligned(4))), to[64] __attribute__((aligned(4)));
static unsigned char chain[64] __attribute__((aligned(4)));
static volatile unsigned char order[32];
static volatile int happened, frames, lines;

static void event(int what)
{
    if (happened < 32) order[happened++] = what;
}

IRQ static void dma_done(void) { event(0x68); B(CH2) = 0xFF; }
IRQ static void dma_error(void) { event(0x69); B(CH2) = 0xFF; }
IRQ static void sample_done(void) { event(0x6A); B(CH3) = 0xFF; }
IRQ static void sample_error(void) { event(0x6B); B(CH3) = 0xFF; }
static void opm(int reg, int value) { B(0xE90001) = reg; B(0xE90003) = value; }
IRQ static void sound(void)
{
    int status = B(0xE90003);

    event(0x43);
    event(status);
    opm(0x14, 0x3F & (0x0F | status << 4));
}
IRQ static void display(void) { event(0x46); frames++; }
IRQ static void raster(void) { event(0x4E); lines++; }
/* The YM3802 asks until its cause is cleared in register 3. */
IRQ static void midi(void) { event(0x80); event(B(0xEAFA01)); B(0xEAFA07) = 0xFF; }

static void hash(const unsigned char *at, int count)
{
    unsigned long sum = 0;

    while (count--) sum = (sum << 5 | sum >> 27) ^ *at++;
    note(sum);
}

static void clean(void)
{
    int i;

    for (i = 0; i < 64; i++) {
        from[i] = i * 7 + 1;
        to[i] = 0xEE;
    }
    happened = 0;
}

static void channel(unsigned long ch)
{
    note((unsigned long)B(ch) << 24 | (unsigned long)B(ch + 1) << 16 | (unsigned long)B(ch + 7) << 8);
    note((unsigned long)W(ch + 10) << 16 | W(ch + 26));
    note(L(ch + 12) - (unsigned long)from);
    note(L(ch + 20) - (ch == CH3 ? 0 : (unsigned long)from));
    note(L(ch + 28) ? L(ch + 28) - (unsigned long)from : 0);
}

static void events(void)
{
    int i;

    note(happened);
    for (i = 0; i < happened; i++) note(order[i]);
}

/* A channel at rest, with its error and end taken back. */
static void rest(unsigned long ch)
{
    B(ch + 7) = 0x10;
    B(ch) = 0xFF;
    B(ch + 1) = 0xFF;
    B(ch + 7) = 0;
    L(ch + 28) = 0;
    W(ch + 26) = 0;
}

static void set(unsigned long ch, int dcr, int ocr, int scr, unsigned long memory, unsigned long device, int count)
{
    rest(ch);
    B(ch + 4) = dcr;
    B(ch + 5) = ocr;
    B(ch + 6) = scr;
    W(ch + 10) = count;
    L(ch + 12) = memory;
    L(ch + 20) = device;
}

static void pause(long loops)
{
    while (loops--) __asm__ volatile("nop");
}

static void block(int at, unsigned long address, int count, unsigned long next)
{
    L(chain + at) = address;
    W(chain + at + 4) = count;
    if (next != 1) L(chain + at + 6) = next;
}

static void transfers(void)
{
    int port, size, scr, way;

    for (port = 0; port < 2; port++)
        for (size = 0; size < 4; size++)
            for (scr = 0; scr < 16; scr++)
                for (way = 0; way < 2; way++) {
                    if ((scr & 3) == 3 || scr >> 2 == 3) continue;
                    clean();
                    set(CH2, port * 8, way * 128 | size << 4 | 1, scr, (unsigned long)from + 24,
                        (unsigned long)to + 24, 3);
                    B(CH2 + 7) = 0x80;
                    channel(CH2);
                    hash(from, 64);
                    hash(to, 64);
                }
}

static void endings(void)
{
    static const struct { unsigned long memory, device; int size; } bad[] = {
        {0xEC0000, 0, 0}, {0, 0xEC0000, 0}, {1, 0, 1}, {0, 1, 1}, {1, 0, 2}, {0, 1, 2}, {1, 1, 0}};
    int i, way;

    for (i = 0; i < 7; i++)
        for (way = 0; way < 2; way++) {
            clean();
            set(CH2, 8, way * 128 | bad[i].size << 4 | 1, 5,
                bad[i].memory > 1 ? bad[i].memory : (unsigned long)from + bad[i].memory,
                bad[i].device > 1 ? bad[i].device : (unsigned long)to + bad[i].device, 3);
            /* The oracle loses the code of an error of the first kind when
               the channel may interrupt, and of the second when it may not:
               its macro ends in an `if` that takes the `else` after it. */
            B(CH2 + 7) = way ? 0x88 : 0x80;
            pause(20);
            note(B(CH2 + 1));
            note(B(CH2 + 7));
            note(W(CH2 + 10));
            events();
        }
    /* no count; a start twice; an abort at rest and in the middle; a halt */
    clean(); set(CH2, 8, 1, 5, (unsigned long)from, (unsigned long)to, 0);
    B(CH2 + 7) = 0x88; pause(20); channel(CH2); events();
    clean(); set(CH2, 8, 1, 5, (unsigned long)from, (unsigned long)to, 2);
    B(CH2 + 7) = 0x80; W(CH2 + 10) = 2; B(CH2 + 7) = 0x88; pause(20); channel(CH2); events();
    clean(); set(CH2, 8, 1, 5, (unsigned long)from, (unsigned long)to, 2);
    B(CH2 + 7) = 0x18; pause(20); channel(CH2); events();
    clean(); set(CH2, 8, 2, 5, (unsigned long)from, (unsigned long)to, 9);
    B(CH2 + 7) = 0x88; pause(200); channel(CH2);
    B(CH2 + 7) = 0x18; pause(20); channel(CH2); events();
    clean(); set(CH2, 8, 2, 5, (unsigned long)from, (unsigned long)to, 9);
    B(CH2 + 7) = 0x88; B(CH2 + 7) = 0x28; pause(20); channel(CH2);
    B(CH2 + 5) = 1; B(CH2 + 7) = 0x88; pause(20); channel(CH2); events();
    /* one operand in a turn */
    for (i = 0; i < 4; i += 3) {
        clean(); set(CH2, 8, i, 5, (unsigned long)from, (unsigned long)to, 9);
        B(CH2 + 7) = 0x88; pause(4000); channel(CH2); hash(to, 64); events();
    }
    /* a block that goes on, and one that goes on into nothing */
    clean(); set(CH2, 8, 0, 5, (unsigned long)from, (unsigned long)to, 4);
    B(CH2 + 7) = 0x88; L(CH2 + 28) = (unsigned long)from + 20; W(CH2 + 26) = 3; B(CH2 + 7) = 0x48;
    pause(4000); channel(CH2); hash(to, 64); events();
    clean(); set(CH2, 8, 0, 5, (unsigned long)from, (unsigned long)to, 4);
    B(CH2 + 7) = 0x88; L(CH2 + 28) = (unsigned long)from + 20; B(CH2 + 7) = 0x48;
    pause(4000); channel(CH2); hash(to, 64); events();
    clean(); set(CH2, 8, 0, 5, (unsigned long)from, (unsigned long)to, 4);
    B(CH2 + 7) = 0x48; pause(200); channel(CH2); events();
}

static void chains(void)
{
    int link, blocks;

    for (link = 0; link < 2; link++)
        for (blocks = 0; blocks < 4; blocks++) {
            int step = link ? 10 : 6, i;

            clean();
            for (i = 0; i < 4; i++)
                block(i * step, (unsigned long)from + 40 - i * 9, i + 2,
                      link ? (i + 1 < blocks ? (unsigned long)chain + (i + 1) * step : 0) : 1);
            set(CH2, 8, link ? 0x0D : 0x09, 5, 0, (unsigned long)to, 0);
            L(CH2 + 28) = (unsigned long)chain;
            W(CH2 + 26) = blocks;
            B(CH2 + 7) = 0x88;
            pause(20);
            channel(CH2);
            hash(to, 64);
            events();
        }
    /* an empty block, first and second */
    for (blocks = 0; blocks < 2; blocks++) {
        clean();
        block(0, (unsigned long)from, blocks * 2, 1);
        block(6, (unsigned long)from + 9, 0, 1);
        set(CH2, 8, 0x09, 5, 0, (unsigned long)to, 0);
        L(CH2 + 28) = (unsigned long)chain;
        W(CH2 + 26) = 2;
        B(CH2 + 7) = 0x88;
        pause(20);
        channel(CH2);
        events();
    }
}

static void await(int count, long loops)
{
    while (happened < count && loops--) __asm__ volatile("nop");
}

static void chips(void)
{
    int i, tries;

    /* timers of the YM2151: the status with and without its enable, then
       which one comes first */
    for (i = 0; i < 4; i++) {
        clean();
        B(0xE88009) &= ~0x08;
        opm(0x14, 0x30);
        opm(0x10, 0xF0); opm(0x11, 0); opm(0x12, 0xF8);
        opm(0x14, 0x03 | i << 2);
        pause(40000);
        note(B(0xE90003));
        opm(0x14, 0x30);
        note(B(0xE90003));
    }
    B(0xE8800D) = ~0x08;
    B(0xE88009) |= 0x08; B(0xE88015) |= 0x08;
    clean();
    opm(0x10, 0x80); opm(0x11, 0); opm(0x12, 0xD3);
    opm(0x14, 0x3F);
    await(12, 200000);
    opm(0x14, 0x30);
    events();
    B(0xE88009) &= ~0x08;
    /* the MSM6258 and its channel */
    note(B(0xE92001));
    B(0xE92001) = 2; note(B(0xE92001));
    clean();
    set(CH3, 0x80, 0x32, 4, (unsigned long)from, 0xE92003, 60);
    B(CH3 + 7) = 0x88;
    await(1, 200000);
    channel(CH3); events();
    B(0xE92001) = 1; note(B(0xE92001));
    clean();
    set(CH3, 0x80, 0x32, 4, (unsigned long)from, 0xE92003, 60);
    B(CH3 + 7) = 0x88; B(CH3 + 7) = 0x18;
    await(1, 9000);
    note(B(CH3 + 1)); events();
    /* the display pin, both edges, and the raster line, both edges */
    for (i = 0; i < 4; i++) {
        unsigned char edges = B(0xE88003);

        clean();
        B(0xE88003) = (edges & ~0x50) | (i & 1) << 4 | (i & 2) << 5;
        W(0xE80012) = 200;
        B(0xE8800D) = ~0x40; B(0xE8800B) = ~0x40;
        B(0xE88009) |= 0x40; B(0xE88015) |= 0x40;
        B(0xE88007) |= 0x40; B(0xE88013) |= 0x40;
        await(1, 200000);
        happened = 0;
        for (tries = 0; tries < 5 && (order[0] != 0x46 || !happened); tries++) {
            happened = 0;
            await(1, 200000);
        }
        await(7, 200000);
        B(0xE88009) &= ~0x40; B(0xE88007) &= ~0x40;
        events();
        B(0xE88003) = edges;
    }
    /* STOP ends with an interrupt */
    clean();
    B(0xE88009) |= 0x40;
    /* the 1/100 second timer may end it first */
    for (tries = 0; tries < 50 && !happened; tries++) __asm__ volatile("stop #0x2000");
    note(happened > 0);
    B(0xE88009) &= ~0x40;
    /* the MIDI board */
    B(0xEAFA03) = 0x80; B(0xEAFA03) = 0;
    B(0xEAFA09) = 0x80;
    B(0xEAFA03) = 5; note(B(0xEAFA09));
    note(B(0xEAFC04)); note(B(0xEAE000));
    clean();
    B(0xEAFA03) = 0; B(0xEAFA0D) = 0xC2;
    B(0xEAFA03) = 8; B(0xEAFA0D) = 0x00; B(0xEAFA0F) = 0x82;
    B(0xEAFA09) = 0x00; B(0xEAFA0B) = 0x85;
    B(0xEAFA03) = 5; B(0xEAFA0D) = 0xFE; note(B(0xEAFA09));
    await(8, 200000);
    B(0xEAFA03) = 0; B(0xEAFA0D) = 0;
    events();
    B(0xEAFA03) = 0x80;
}

int main(void)
{
    static const struct { int vector; void (*handler)(void); } mine[] = {
        {0x68, dma_done}, {0x69, dma_error}, {0x6A, sample_done}, {0x6B, sample_error}, {0x43, sound},
        {0x46, display}, {0x4E, raster}, {0x8E, midi}, {0x82, midi}, {0x8C, midi}};
    unsigned long kept[10], stack;
    unsigned char mfp[4], vectors[4];
    int i;

    stack = CALL(0x20, LONG(0));
    for (i = 0; i < 10; i++) {
        kept[i] = L(mine[i].vector * 4);
        L(mine[i].vector * 4) = (unsigned long)mine[i].handler;
    }
    mfp[0] = B(0xE88007); mfp[1] = B(0xE88009); mfp[2] = B(0xE88013); mfp[3] = B(0xE88015);
    vectors[0] = B(CH2 + 0x25); vectors[1] = B(CH2 + 0x27); vectors[2] = B(CH3 + 0x25); vectors[3] = B(CH3 + 0x27);
    B(CH2 + 0x25) = 0x68; B(CH2 + 0x27) = 0x69; B(CH3 + 0x25) = 0x6A; B(CH3 + 0x27) = 0x6B;
    note(0x53540001); transfers();
    note(0x53540002); endings();
    note(0x53540003); chains();
    note(0x53540004); chips();
    rest(CH2); rest(CH3);
    B(CH2 + 0x25) = vectors[0]; B(CH2 + 0x27) = vectors[1]; B(CH3 + 0x25) = vectors[2]; B(CH3 + 0x27) = vectors[3];
    B(0xE88007) = mfp[0]; B(0xE88009) = mfp[1]; B(0xE88013) = mfp[2]; B(0xE88015) = mfp[3];
    for (i = 0; i < 10; i++) L(mine[i].vector * 4) = kept[i];
    CALL(0x20, LONG(stack));
    finish();
    return 0;
}
