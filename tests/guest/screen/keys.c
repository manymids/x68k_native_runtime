/* What F1 to F10 give before a program defines them, by _FNCKEY 0. Left out are
   the labels for the row of keys and the keys with Shift, which are names and
   commands of M0's own, and the arrows and the keys around them, which
   HISTORY.X changes. */
#define MARKER 0x4B455953 /* KEYS */
#define TABLE 200
#include "../exec/common.h"

int main(void)
{
    static unsigned char all[712];
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    note(CALL(0x21, 0, LONG(all)));
    for (i = 0; i < 10; i++) {
        note(all[i * 32]);
        note(*(long *)(all + i * 32 + 8));
    }
    finish();
    return 0;
}
