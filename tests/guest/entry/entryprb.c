/* Registers at the first instruction of a normal .X, before any call.
   Built with -nostartfiles so the C runtime does not run first. */
#include <x68k/dos.h>

unsigned long dsnap[8];
unsigned long asnap[8];
unsigned short ssnap;
unsigned long entry_pc;

static void hex_out(unsigned long value, int nibbles)
{
    int i;

    for (i = nibbles - 1; i >= 0; i--) {
        unsigned int n = (value >> (i * 4)) & 0xF;
        _dos_putchar(n < 10 ? '0' + n : 'A' + (n - 10));
    }
}

void report(void)
{
    int i;

    _dos_print("ENTRY\r\nPC=");
    hex_out(entry_pc, 8);
    _dos_print(" SR=");
    hex_out(ssnap, 4);
    _dos_print("\r\nD");
    for (i = 0; i < 8; i++) {
        _dos_putchar(' ');
        hex_out(dsnap[i], 8);
    }
    _dos_print("\r\nA");
    for (i = 0; i < 8; i++) {
        _dos_putchar(' ');
        hex_out(asnap[i], 8);
    }
    _dos_print("\r\n");
}
