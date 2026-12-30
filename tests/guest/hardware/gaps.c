/* What is read, before and after a write, where the devices leave their 8 KiB
 * pages empty. The arithmetic board, expansion boards and memory that is not there are not asked. */
#define MARKER 0x47415053 /* GAPS */
#define TABLE 20000
#include "../exec/common.h"

#define B(a) (*(volatile unsigned char *)(a))
#define W(a) (*(volatile unsigned short *)(a))

int main(void)
{
    static const unsigned long gaps[][2] = {
        {0xE80500, 0xE82000}, {0xE82800, 0xE84000}, {0xE84100, 0xE86000}, {0xE88040, 0xE8A000}, {0xE90100, 0xE92000},
        {0xE94100, 0xE96000}, {0xE98100, 0xE9A000}, {0xE9A100, 0xE9C000}, {0xE9C100, 0xE9E000}, {0xEB0820, 0xEB8000}};
    int i;
    unsigned long at;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    dos(0x20, (unsigned long[]){0}, 4);
    for (i = 0; i < 10; i++) {
        note(0x53540001 + i);
        for (at = gaps[i][0]; at < gaps[i][1]; at += i == 9 ? 0x3C6 : 0x1C2) {
            note((unsigned long)W(at) << 16 | W(at + 2));
            if (i != 3) { B(at + 1) = 0x5A; W(at + 2) = 0x1234; note((unsigned long)W(at) << 16 | W(at + 2)); }
        }
    }
    finish();
    return 0;
}
