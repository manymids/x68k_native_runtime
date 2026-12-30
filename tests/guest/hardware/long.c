/* For the host's own limits, not for a comparison with M0. First 25 seconds of
   samples, which the call waits for. Then a chain of the DMA controller that
   names itself, at the full speed: it never ends. */
#include "../exec/common.h"
#define B(at) (*(volatile unsigned char *)(at))
#define W(at) (*(volatile unsigned short *)(at))
#define L(at) (*(volatile unsigned long *)(at))

int main(void)
{
    static unsigned short link[5];
    register long d0 __asm__("d0") = 0x60;
    register long d1 __asm__("d1") = 0x103;
    register long d2 __asm__("d2") = 0xFF02;
    register long a1 __asm__("a1") = 0x100000;

    __asm__ volatile("trap #15" : "+d"(d0), "+d"(d1), "+d"(d2), "+a"(a1) : : "a0", "a2", "cc", "memory");
    CALL(0x09, LONG("played"));
    CALL(0x20, 0, 0);
    L(link) = 0x100000;
    link[2] = 1;
    L(link + 3) = (unsigned long)link;
    B(0xE84080) = 0xFF;
    B(0xE84085) = 0x0D;
    B(0xE84086) = 0x04;
    L(0xE84094) = 0x110000;
    L(0xE8409C) = (unsigned long)link;
    B(0xE84087) = 0x80;
    for (;;) { }
}
