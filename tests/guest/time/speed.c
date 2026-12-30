/* How much work a program gets done in a time, by the vertical interrupt.
 *
 * A loop of short instructions, with the interrupts as they come and with the
 * console, for 60 pictures each. The table has the turns of the loop, and how
 * often IOCS's clock and timer D came meanwhile. */
#define MARKER 0x53504544 /* SPED */
#define TABLE 200
#include "../exec/common.h"

#define B(at) (*(volatile unsigned char *)(at))

static volatile unsigned long pictures, ticks;

__attribute__((interrupt_handler)) static void picture(void) { pictures++; B(0xE8800F) = 0xBF; }
__attribute__((interrupt_handler)) static void tick(void) { ticks++; B(0xE88011) = 0xEF; }

static void iocs(long n, long a, const char *text)
{
    register long d0 __asm__("d0") = n;
    register long d1 __asm__("d1") = a;
    register const char *a1 __asm__("a1") = text;

    __asm__ volatile("trap #15" : "+d"(d0), "+d"(d1), "+a"(a1) : : "d2", "a0", "a2", "cc", "memory");
}

static void spell(int what)
{
    unsigned long turns = 0, from;

    from = pictures;
    while (pictures == from) {}
    ticks = 0;
    from = pictures;
    while (pictures - from < 60) {
        turns++;
        if (what == 1) iocs(0x20, 'x', 0);
        if (what == 2) iocs(0x21, 0, "0123456789\r\n");
        if (what == 3) CALL(0x09, LONG("0123456789\r\n"));
        if (what == 4) iocs(0x54, 0, 0);
    }
    note(turns);
    note(ticks);
}

int main(void)
{
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    dos(0x20, (unsigned long[]){0}, 4);
    W32(0x44 * 4) = (unsigned long)tick;
    W32(0x4E * 4) = (unsigned long)picture;
    *(volatile unsigned short *)0xE80012 = 100;
    B(0xE88003) &= ~0x40;
    B(0xE8801D) &= 0xF0;
    B(0xE88025) = 100;
    B(0xE88007) |= 0x40; B(0xE88013) |= 0x40;
    B(0xE88009) |= 0x10; B(0xE88015) |= 0x10;
    B(0xE8801D) |= 7;
    for (i = 0; i < 5; i++) spell(i);
    B(0xE88013) &= ~0x40; B(0xE88007) &= ~0x40;
    B(0xE88015) &= ~0x10; B(0xE88009) &= ~0x10; B(0xE8801D) &= 0xF0;
    finish();
    return 0;
}
