/* Busy loop that should land in the guest bucket. */
#include <x68k/dos.h>

int main(void)
{
    volatile int i;

    for (i = 0; i < 20000; i++)
        __asm__ __volatile__("nop");
    _dos_print("GUEST\r\n");
    return 0;
}
