/* Run the script ref.bin, which make_script.py wrote, through the IOCS. The
   table gets what the calls return: places and sizes, which do not depend on
   the font. Its last eight longs are sums of the text and the graphic VRAM,
   which do. $FE4 holds the address of the table, $FE8 its length, and $FE0 gets
   `FREF` at the end. */
#include <x68k/dos.h>

#define W8(address) (*(volatile unsigned char *)(address))
#define W16(address) (*(volatile unsigned short *)(address))
#define W32(address) (*(volatile unsigned long *)(address))

struct regs {
    unsigned long d0, d1, d2, d3, d4, a1;
};

extern const unsigned short script[];
__asm__("\t.globl script\n\t.even\nscript:\n\t.incbin \"ref.bin\"\n\t.even\n");

static unsigned long table[12000];
static unsigned long *next = table;
static struct regs r;
static unsigned short shape[64];
static unsigned short block[8];

static unsigned long call(int function, unsigned long d1, unsigned long d2)
{
    r.d0 = function;
    r.d1 = d1;
    r.d2 = d2;
    __asm__ volatile("lea %0,%%a2\n\tmovem.l (%%a2),%%d0-%%d4\n\tmove.l 20(%%a2),%%a1\n\t"
                     "trap #15\n\t"
                     "movem.l %%d0-%%d4,(%%a2)\n\tmove.l %%a1,20(%%a2)"
                     : "+m"(r)
                     :
                     : "d0", "d1", "d2", "d3", "d4", "a0", "a1", "a2", "cc", "memory");
    return r.d0;
}

static unsigned long call_at(int function, unsigned long d1, unsigned long d2, const void *pointer)
{
    r.a1 = (unsigned long)pointer;
    return call(function, d1, d2);
}

static void sum(unsigned long from, long words)
{
    unsigned long first = 0, second = 0;

    __asm__ volatile("move.l %2,%%a0\n\tmove.l %3,%%d2\n"
                     "1:\tadd.l (%%a0)+,%0\n\tadd.l %0,%1\n\tsubq.l #1,%%d2\n\tbne.s 1b"
                     : "+d"(first), "+d"(second)
                     : "g"(from), "g"(words)
                     : "d2", "a0", "cc", "memory");
    *next++ = first;
    *next++ = second;
}

int main(void)
{
    const unsigned short *at = script;
    int i, j, bytes, lines;
    const unsigned char *dots;
    unsigned char *screen;

    call(0x10, 16, 0);
    call(0x90, 0, 0);
    call(0x1f, 0, 0);
    call(0x22, 3, 0);
    for (;;) {
        switch (*at++) {
        case 0:
            goto done;
        case 1:
            *next++ = call(0x22, *at++, 0);
            break;
        case 2:
            *next++ = call(0x23, at[0], at[1]);
            at += 2;
            break;
        case 3:
            for (i = *at++; i; i--) {
                *next++ = call(0x20, *at++, 0);
            }
            break;
        case 4:
            *next++ = call_at(0x21, 0, 0, at + 1);
            at += 1 + *at / 2 + 1;
            break;
        case 5:
            call(0x2a, *at++, 0);
            break;
        case 6:
            call(0x2b, *at++, 0);
            break;
        case 7:
            call(0x24, 0, 0);
            break;
        case 8:
            block[0] = at[0];
            block[1] = at[1];
            *(unsigned long *)(block + 2) = (unsigned long)(at + 6);
            block[4] = at[2];
            block[5] = at[3];
            block[6] = at[4];
            *next++ = call_at(0xbd, 0, 0, block);
            at += 6 + at[5] / 2 + 1;
            break;
        case 9:
            call_at(0x19, (unsigned long)at[1] << 16 | at[0], 0, shape);
            *next++ = *(unsigned long *)shape;
            call(0x15, at[4], 0);
            call_at(0x1b, at[2], at[3], shape);
            call(0x15, 1, 0);
            at += 5;
            break;
        case 10:
            dots = (const unsigned char *)call(0x16, at[0], at[1]);
            *next++ = r.d1;
            *next++ = r.d2;
            bytes = (r.d1 & 0xffff) + 1;
            lines = (r.d2 & 0xffff) + 1;
            screen = (unsigned char *)0xe00000 + at[4] * 0x20000 + at[3] * 128L + at[2];
            for (i = 0; i < lines; i++) {
                for (j = 0; j < bytes; j++) {
                    screen[i * 128 + j] = *dots++;
                }
            }
            at += 5;
        }
        /* The cursor stays off: some calls turn it on again. */
        call(0x1f, 0, 0);
    }
done:
    for (i = 0; i < 3; i++) {
        sum(0xe00000 + (i < 2 ? i * 0x20000L : 0x40000), i < 2 ? 0x8000 : 0x10000);
    }
    W16(0xe80028) |= 0x0800;
    sum(0xc00000, 0x20000);

    W32(0xfe4) = (unsigned long)table;
    W32(0xfe8) = (unsigned long)next - (unsigned long)table;
    W32(0xfe0) = 0x46524546;
    for (;;) {
    }
}
