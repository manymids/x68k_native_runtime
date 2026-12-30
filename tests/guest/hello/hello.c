#include <x68k/dos.h>

int main(void)
{
    _dos_print("hello\r\n");
    _dos_exit2(0);
}
