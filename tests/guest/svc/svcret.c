/* Return values of the P1 calls, with D0 set to a known pattern first.
   The command name has no underscore. */
#include <x68k/dos.h>

static unsigned long saved[2];

static void hex8(unsigned long value)
{
    int i;

    for (i = 7; i >= 0; i--) {
        unsigned int n = (value >> (i * 4)) & 0xF;
        _dos_putchar(n < 10 ? '0' + n : 'A' + (n - 10));
    }
}

static void line(const char *tag, unsigned long value)
{
    _dos_print(tag);
    _dos_putchar(' ');
    hex8(value);
    _dos_print("\r\n");
}

static const char hi[] = "Hi";
static const char crlf[] = "AB\r\n";

static void probe_print(void)
{
    const char *p = hi;

    __asm__ volatile(
        "move.l #0x11111111,%%d0\n\t"
        "move.l %[p],%%sp@-\n\t"
        ".short 0xff09\n\t"
        "move.l %%d0,saved\n\t"
        "addq.l #4,%%sp\n\t"
        :
        : [p] "r"(p)
        : "d0", "cc", "memory");
    line("PRINT", saved[0]);
}

static void probe_putchar(void)
{
    __asm__ volatile(
        "move.l #0x22222222,%%d0\n\t"
        "move.w #81,%%sp@-\n\t"
        ".short 0xff02\n\t"
        "move.l %%d0,saved\n\t"
        "addq.l #2,%%sp\n\t"
        :
        :
        : "d0", "cc", "memory");
    line("PUTCHAR", saved[0]);
}

static void probe_vernum(void)
{
    __asm__ volatile(
        "move.l #0x33333333,%%d0\n\t"
        ".short 0xff30\n\t"
        "move.l %%d0,saved\n\t"
        :
        :
        : "d0", "cc", "memory");
    line("VERNUM", saved[0]);
}

static void probe_b_putc(void)
{
    __asm__ volatile(
        "moveq #32,%%d0\n\t"
        "moveq #90,%%d1\n\t"
        "trap #15\n\t"
        "move.l %%d0,saved\n\t"
        :
        :
        : "d0", "d1", "cc", "memory");
    line("BPUTC", saved[0]);
    __asm__ volatile(
        "moveq #32,%%d0\n\t"
        "moveq #90,%%d1\n\t"
        "trap #15\n\t"
        "move.l %%d0,saved\n\t"
        :
        :
        : "d0", "d1", "cc", "memory");
    line("BPUTC2", saved[0]);
}

static void probe_b_print(void)
{
    const char *p = crlf;

    line("STR", (unsigned long)p);
    __asm__ volatile(
        "move.l %[p],%%a1\n\t"
        "moveq #33,%%d0\n\t"
        "trap #15\n\t"
        "move.l %%d0,saved\n\t"
        "move.l %%a1,saved+4\n\t"
        :
        : [p] "r"(p)
        : "d0", "a1", "cc", "memory");
    line("BPRINT", saved[0]);
    line("A1", saved[1]);
}

int main(void)
{
    _dos_print("RET\r\n");
    probe_print();
    probe_putchar();
    probe_vernum();
    probe_b_putc();
    probe_b_print();
    _dos_print("X2\r\n");
    _dos_exit2(3);
}
