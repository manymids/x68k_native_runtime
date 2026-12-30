/* One DOS _PRINT. Human's print path calls IOCS before RTE. */
#include <x68k/dos.h>

int main(void)
{
    _dos_print("NEST\r\n");
    return 0;
}
