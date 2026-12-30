/* The time of calls where the program goes on elsewhere: in a child, after
 * `_B_SUPER`, and in an interrupt that comes in the middle of a call.
 *
 * The table has units of 500 cycles, by the MFP's timer D. A child is loaded
 * before the clock starts, so the disk is not in its time. */
#define MARKER 0x4E455354 /* NEST */
#define TABLE 200
#include "../exec/common.h"

#define B(at) (*(volatile unsigned char *)(at))

static volatile unsigned long wraps, asked;
static volatile int asks;

/* Asks IOCS for the date, when it is told to. */
__attribute__((interrupt_handler)) static void wrap(void)
{
    wraps++;
    B(0xE88011) = 0xEF;
    if (asks) {
        asked++;
        __asm__ volatile("moveq #0x54,%%d0\n\ttrap #15" : : : "d0", "d1", "d2", "a0", "a1", "a2", "cc", "memory");
    }
}

static unsigned long now(void)
{
    unsigned long w, t;

    do {
        w = wraps;
        t = B(0xE88025);
    } while (w != wraps || (B(0xE8800D) & 0x10));
    return w * 256 + (256 - (t ? t : 256));
}

static void iocs(int number, int count, long d1)
{
    register int left __asm__("d3") = count;
    register long n __asm__("d4") = number, a __asm__("d5") = d1;

    __asm__ volatile("1:\tmove.l %1,%%d0\n\tmove.l %2,%%d1\n\ttrap #15\n\tsubq.w #1,%0\n\tbne.s 1b"
                     : "+d"(left) : "d"(n), "d"(a) : "d0", "d1", "d2", "a0", "a1", "a2", "cc", "memory");
}

/* To user mode and back, `count` times. */
static void modes(int count)
{
    register int left __asm__("d3") = count;

    __asm__ volatile("move.l %%usp,%%a3\n\tmove.l %%a3,-(%%sp)\n\tlea -400(%%sp),%%a3\n\tmove.l %%a3,%%usp\n\t"
                     "move.l %%sp,%%a1\n"
                     "1:\tmove.l #0x81,%%d0\n\ttrap #15\n\t" /* user mode */
                     "suba.l %%a1,%%a1\n\tmove.l #0x81,%%d0\n\ttrap #15\n\t"
                     "movea.l %%d0,%%a1\n\tsubq.w #1,%0\n\tbne.s 1b\n\t"
                     "movea.l %%a1,%%sp\n\tmove.l (%%sp)+,%%a3\n\tmove.l %%a3,%%usp"
                     : "+d"(left) : : "d0", "d1", "d2", "a0", "a1", "a2", "a3", "cc", "memory");
}

/* Asks for the date so many times and ends. */
static unsigned short kid[] = {0x3E3C, 0, 0x7054, 0x4E4F, 0x51CF, 0xFFFA, 0xFF00};

static void child(int count)
{
    unsigned short four[3];
    unsigned long from;

    kid[1] = count - 1;
    put("KID.R", kid, sizeof kid);
    exec(1, "KID.R", "\0", 0);
    four[0] = 4;
    four[1] = regs[12] >> 16;
    four[2] = regs[12];
    from = now();
    exec_call(four, 6);
    note(now() - from);
}

#define TIMED(what) do { unsigned long from = now(); what; note(now() - from); } while (0)

int main(void)
{
    dos(0x20, (unsigned long[]){0}, 4);
    B(0xE8801D) &= 0xF0;
    W32(0x44 * 4) = (unsigned long)wrap;
    B(0xE88025) = 0;
    B(0xE88009) |= 0x10; B(0xE88015) |= 0x10;
    B(0xE8801D) |= 7;
    child(200);
    child(3000);
    TIMED(modes(100));
    TIMED(modes(2100));
    TIMED(iocs(0x2A, 20, 2));
    asks = 1;
    asked = 0;
    TIMED(iocs(0x2A, 20, 2));
    note(asked);
    B(0xE88015) &= ~0x10; B(0xE88009) &= ~0x10; B(0xE8801D) &= 0xF0;
    finish();
    return 0;
}
