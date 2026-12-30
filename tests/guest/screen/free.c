/* _DSKFRE ($FF36) on two drives: which numbers are drives, what is written,
   and that what it gives is the free part of that. The sizes themselves are
   the disk's. The same file runs on M0 and on M3. $FE4 holds the address of
   the table, $FE8 its length, and $FE0 gets `FREE`. */
#define MARKER 0x46524545
#define TABLE 400
#include "../exec/common.h"

int main(void)
{
    static const unsigned short drives[] = {0, 1, 2, 5, 26, 27, 255, 0xFFFF, 0x100, 0x101, 0x102, 0x8002};
    static unsigned short space[6];
    int i, k;

    for (i = 0; i < 12; i++) {
        long free;

        note(0x53540000 + i);
        for (k = 0; k < 6; k++) space[k] = 0x5A5A;
        free = CALL(0x36, drives[i], LONG(space));
        note(free < 0 ? free : free == (long)space[0] * space[2] * space[3]);
        note(space[0] <= space[1] && space[1] != 0x5A5A);
        note(space[3]);
        note(space[4]);
    }
    finish();
    return 0;
}
