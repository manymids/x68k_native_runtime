/* _DRVCTRL of drive B, which has a disk: locks of the disk and of its button,
 * and what the calls say about the lamp. Nothing asks for the disk to come
 * out (1): the oracle's would be gone. */
#define MARKER 0x44435452 /* DCTR */
#define TABLE 4000
#include "../exec/common.h"

int main(void)
{
    static const unsigned char order[] = {0, 2, 0, 3, 0, 2, 2, 0, 3, 3, 0, 4, 0, 5, 0, 4, 4, 5, 0, 2, 4, 0, 5, 3, 0, 2, 4, 3, 0, 5, 0, 6, 7, 8, 9, 10, 16, 0x7F, 0xFF, 0};
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    for (i = 0; i < (int)sizeof order; i++) note(CALL(0x0F, order[i] << 8 | 2));
    for (i = 0; i < 6; i++) if (i != 1) { note(CALL(0x0F, i << 8 | 26)); note(CALL(0x0F, i << 8 | 27)); note(CALL(0x0F, i << 8 | 0x82)); }
    finish();
    return 0;
}
