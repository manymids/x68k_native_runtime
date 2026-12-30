/* Body of an EXEC child. The loop runs after DOS has RTE'd into the child. */
#include <x68k/dos.h>

int main(void)
{
    volatile int i;

    for (i = 0; i < 20000; i++)
        __asm__ __volatile__("nop");
    _dos_print("CHILD\r\n");
    return 0;
}
