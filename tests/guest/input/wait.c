/* Echo keys until RETURN. It waits inside `_B_KEYINP`, so the host has to let
   time pass and bring the keys in. The exit code is how many interrupts the
   guest's own routine in front of the key interrupt has seen. */
#include <x68k/dos.h>

static volatile int seen;
static unsigned long old;

__asm__(".globl hook\nhook:\n\taddq.l #1,seen\n\tmove.l old,-(%sp)\n\trts\n");
extern void hook(void);

static unsigned long call(int function, unsigned long d1)
{
    register unsigned long d0 __asm__("d0") = function;
    register unsigned long one __asm__("d1") = d1;

    __asm__ volatile("trap #15" : "+d"(d0), "+d"(one) : : "d2", "a0", "a1", "a2", "cc", "memory");
    return d0;
}

int main(void)
{
    unsigned long key;

    old = *(volatile unsigned long *)0x130;
    *(volatile unsigned long *)0x130 = (unsigned long)hook;
    while (((key = call(0, 0)) & 0xff) != 13) {
        call(0x20, key & 0xff);
    }
    *(volatile unsigned long *)0x130 = old;
    _dos_exit2(seen);
}
