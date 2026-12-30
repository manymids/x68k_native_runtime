/* _B_SUPER back to user mode from another depth of the stack than the one it
   was called at: which stack the user has then. */
#define MARKER 0x5354434B /* STCK */
#define TABLE 100
#include "../exec/common.h"

static long seen[3];

/* Down by `bytes` in supervisor mode, and back. The 64 bytes above are for
   what is pushed when `bytes` is negative. */
__attribute__((noinline)) static void there(long bytes)
{
    __asm__ volatile(
        "movem.l %%d2-%%d7/%%a2-%%a6,-(%%sp)\n\tmove.l %0,%%d3\n\tmove.l %1,%%a5\n\tlea -64(%%sp),%%sp\n\tmove.l %%sp,%%a4\n\t"
        "sub.l %%a1,%%a1\n\tmoveq #-127,%%d0\n\ttrap #15\n\tmove.l %%d0,%%a3\n\t"
        "move.l %%sp,%%d4\n\tsub.l %%a4,%%d4\n\t"
        "sub.l %%d3,%%sp\n\tmove.l %%a3,%%a1\n\tmoveq #-127,%%d0\n\ttrap #15\n\t"
        "move.l %%sp,%%d5\n\tsub.l %%a4,%%d5\n\tmove.l %%a4,%%sp\n\t"
        "movem.l %%d0/%%d4/%%d5,(%%a5)\n\t"
        "lea 64(%%sp),%%sp\n\tmovem.l (%%sp)+,%%d2-%%d7/%%a2-%%a6"
        : : "d"(bytes), "a"(seen) : "d0", "d1", "a0", "a1", "cc", "memory");
}

int main(void)
{
    static const long depths[] = {0, 4, 8, 64, -4, -16, 0};
    int i, k;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    for (i = 0; i < 7; i++) {
        there(depths[i]);
        for (k = 0; k < 3; k++) note(seen[k]);
    }
    finish();
    return 0;
}
