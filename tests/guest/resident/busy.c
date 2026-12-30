/* What an interrupt sees at the address of _INDOSFLG while the program runs,
   and while a call of DOS or IOCS waits for a key. */
#define MARKER 0x42555331 /* BUS1 */
#define TABLE 1000
#include "go.h"

static long iocs(long number, long d1)
{
    register long d0 asm("d0") = number;
    register long r1 asm("d1") = d1;

    asm volatile("trap #15" : "+d"(d0), "+d"(r1) : : "d2", "a0", "a1", "cc", "memory");
    return d0;
}

static volatile unsigned short *flag;
static volatile int ticks;
static volatile unsigned long saw;
extern void tick(void);
__asm__(".text\n.even\ntick:	movem.l %d0-%d7/%a0-%a6,-(%sp)\n	jsr look\n	movem.l (%sp)+,%d0-%d7/%a0-%a6\n	rte\n");

void look(void)
{
    ticks++;
    if (ticks == 6) {
        saw = *(volatile unsigned long *)flag;
    } else if (ticks == 8) {
        iocs(0x05, 0x1D);
        iocs(0x05, 0x9D);
    }
}

int main(void)
{
    static unsigned char line[20] = {10};
    static const unsigned short calls[] = {0xFF01, 0xFF07, 0xFF08, 0xFF0A, 0xFF0C};
    unsigned short w[7];
    int i, j;

    begin();
    go(0xFFF5, w);
    flag = (volatile unsigned short *)seen[0];
    note(seen[0]);
    {
        register long d0 asm("d0") = 0x6C;
        register long d1 asm("d1") = 1;
        register void *a1 asm("a1") = tick;

        asm volatile("trap #15" : "+d"(d0), "+d"(d1), "+a"(a1) : : "d2", "a0", "cc", "memory");
    }
    for (i = 0; i < 7; i++) {
        note(0xCC000000 | i);
        for (j = 0; j < 7; j++) {
            w[j] = 0;
        }
        w[0] = calls[i] == 0xFF0A ? (unsigned long)line >> 16 : 8;
        w[1] = (unsigned long)line;
        ticks = 0;
        if (i < 5) {
            go(calls[i], w);
        } else if (i == 5) {
            iocs(0x00, 0);
        } else {
            while (ticks < 9) {
            }
            iocs(0x00, 0);
        }
        /* The count, and the number of the call. */
        note(saw >> 16);
        note(i < 5 ? saw >> 8 & 0xFF : 0);
        note(*flag);
    }
    CALL(0x20, 0, 0);
    finish();
}
