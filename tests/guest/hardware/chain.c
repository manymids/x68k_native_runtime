/* A program that takes the F-line vector and TRAP #15, and sends every call on
   to where the vector led before: the calls still work, and _B_SUPER still
   changes the mode. */
#define MARKER 0x4348414E /* CHAN */
#define TABLE 400
#include "../exec/common.h"

void *old_fline, *old_iocs;
volatile unsigned long flines, traps;
void new_fline(void);
void new_iocs(void);
__asm__(".even\nnew_fline:\n\taddq.l #1,flines\n\tmove.l old_fline,-(%sp)\n\trts\n"
        "new_iocs:\n\taddq.l #1,traps\n\tmove.l old_iocs,-(%sp)\n\trts\n");

static void *vector(int number, void *handler)
{
    register void *old __asm__("d0");

    __asm__ volatile("move.l %2,-(%%sp)\n\tmove.w %1,-(%%sp)\n\t.dc.w 0xFF25\n\taddq.l #6,%%sp"
                     : "=d"(old) : "d"((short)number), "d"(handler) : "d1", "d2", "a0", "a1", "a2", "cc", "memory");
    return old;
}
static unsigned long product(unsigned long a, unsigned long b)
{
    register unsigned long x __asm__("d0") = a;
    register unsigned long y __asm__("d1") = b;

    __asm__ volatile(".dc.w 0xFE00" : "+d"(x), "+d"(y) : : "cc");
    return x;
}
static unsigned long version(void)
{
    register unsigned long d0 __asm__("d0");

    __asm__ volatile(".dc.w 0xFF30" : "=d"(d0) : : "d1", "d2", "a0", "a1", "a2", "cc", "memory");
    return d0;
}
/* The status register's high byte before, inside and after, and the answers. */
static void modes(unsigned long *out)
{
    __asm__ volatile("move.l %0,%%a3\n\tmove.w %%sr,%%d3\n\tmove.w %%d3,(%%a3)+\n\t"
                     "moveq #0,%%d1\n\tsuba.l %%a1,%%a1\n\tmove.l #0x81,%%d0\n\ttrap #15\n\t"
                     "move.w %%sr,(%%a3)+\n\tmove.l %%d0,%%a1\n\ttst.l %%d0\n\tsne (%%a3)+\n\tclr.b (%%a3)+\n\t"
                     "move.l #0x81,%%d0\n\ttrap #15\n\tmove.w %%sr,(%%a3)+\n\tmove.l %%d0,(%%a3)+"
                     : : "g"(out) : "d0", "d1", "d2", "d3", "a0", "a1", "a2", "a3", "cc", "memory");
}

int main(void)
{
    static unsigned long seen[4];
    int i;

    note(version() & 0xFFFF);
    old_fline = vector(11, new_fline);
    note(product(1234, 5678));
    note(version() & 0xFFFF);
    note(product(0xFFFFFFFE, 3));
    note(flines);
    old_iocs = vector(47, new_iocs);
    note(flines);
    modes(seen);
    note(traps);
    vector(47, old_iocs);
    vector(11, old_fline);
    note(flines);
    for (i = 0; i < 4; i++) note(seen[i]);
    note(product(3, 4));
    finish();
    return 0;
}
