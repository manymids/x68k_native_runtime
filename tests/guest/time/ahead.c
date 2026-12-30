/* A string that is in a device: reading it changes the device.
 *
 * $E98005 is the control port of the SCC. A write chooses the register that
 * the next read gives, and that read goes back to register 0. The table has
 * the column of the cursor after each call, and what the port gives then. */
#define MARKER 0x41484144 /* AHAD */
#define TABLE 8
#include "../exec/common.h"

#define PORT 0xE98005UL

static long iocs(long n, long a, unsigned long text)
{
    register long d0 __asm__("d0") = n;
    register long d1 __asm__("d1") = a;
    register unsigned long a1 __asm__("a1") = text;

    __asm__ volatile("trap #15" : "+d"(d0), "+d"(d1), "+a"(a1) : : "d2", "a0", "a2", "cc", "memory");
    return d0;
}

int main(void)
{
    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    dos(0x20, (unsigned long[]){0}, 4);
    iocs(0x23, 0, 0);
    *(volatile unsigned char *)PORT = 1;
    CALL(0x09, LONG(PORT));
    note(iocs(0x23, -1, 0));
    note(*(volatile unsigned char *)PORT);
    *(volatile unsigned char *)PORT = 1;
    iocs(0x21, 0, PORT);
    note(iocs(0x23, -1, 0));
    note(*(volatile unsigned char *)PORT);
    /* Graphics are off, so the call reads nothing: register 1 is still there. */
    *(volatile unsigned char *)PORT = 1;
    iocs(0xBA, 0, PORT - 1);
    note(*(volatile unsigned char *)PORT);
    note(*(volatile unsigned char *)PORT);
    finish();
    return 0;
}
