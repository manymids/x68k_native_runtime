/* Hook MFP timer C's vector directly. The IOCS setup calls do not return
 * on this oracle, so the handler is a normal 68000 interrupt (RTE). */
#include <x68k/dos.h>

static volatile int hits;
static volatile unsigned long oldvec;
static volatile unsigned long *vecslot;

static void __attribute__((interrupt)) handler(void)
{
    volatile int i;

    if (hits < 4) {
        for (i = 0; i < 5000; i++)
            __asm__ __volatile__("nop");
        hits++;
    }
    if (hits >= 4 && vecslot)
        *vecslot = oldvec;
}

static void puthex(const char *label, unsigned long n)
{
    char buf[8];
    int i;

    for (i = 7; i >= 0; i--) {
        buf[i] = "0123456789ABCDEF"[n & 15];
        n >>= 4;
    }
    _dos_print(label);
    _dos_print(buf);
    _dos_print("\r\n");
}

int main(void)
{
    volatile unsigned char *vr = (volatile unsigned char *)0x00e88017;
    unsigned vecno;
    volatile int spin;

    hits = 0;
    vecno = (*vr & 0xf0) | 5; /* timer C, see MFP_IntCallback's IPRB scan */
    vecslot = (volatile unsigned long *)(vecno << 2);
    oldvec = *vecslot;
    *vecslot = (unsigned long)handler;
    for (spin = 0; spin < 200000 && hits < 4; spin++)
        ;
    *vecslot = oldvec;
    vecslot = 0;
    puthex("VEC=", vecno);
    puthex("OLD=", oldvec);
    puthex("HITS=", (unsigned long)hits);
    return 0;
}
