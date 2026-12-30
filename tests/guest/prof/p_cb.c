/* Replace the DOS _PRINT vector, then call it.
 * The handler runs inside the DOS frame and must still count as guest. */
#include <x68k/dos.h>
#include <x68k/iocs.h>

static volatile int spins;

static void handler(void)
{
    volatile int i;

    for (i = 0; i < 20000; i++)
        __asm__ __volatile__("nop");
    spins++;
}

static void putdec(int n)
{
    char buf[8];
    int i;

    if (n < 0)
        n = 0;
    for (i = 5; i >= 0; i--) {
        buf[i] = (char)('0' + (n % 10));
        n /= 10;
    }
    buf[6] = 0;
    _iocs_b_print("SPINS=");
    _iocs_b_print(buf);
    _iocs_b_print("\r\n");
}

int main(void)
{
    void *old;

    spins = 0;
    old = _dos_intvcs(0xff09, handler);
    _dos_print("CB\r\n");
    _dos_intvcs(0xff09, old);
    putdec(spins);
    return 0;
}
