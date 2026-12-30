/* Several drivers: which are kept, where, and what their names do (W6.3). */
#define MARKER (0x43484E30 + PART) /* CHN1 */
#define TABLE 3000
#include "../exec/common.h"
#include "driver.h"

int main(void)
{
    long s, i, before = 0;
    unsigned char *at;

    find("XNRCHAR ");
    s = super();
    /* those of ours, in their order, and how far from the one before */
    for (at = header;; at = *(unsigned char **)at) {
        note(0x53540001);
        note(*(long *)(at + 14));
        note(*(long *)(at + 18));
        note(W16(at + 4));
        /* Human68k has its tables of the drives behind a driver of disks */
        note(before ? (long)at - before : 0);
        before = W16(at + 4) & 0x8000 ? (long)at : 0;
        if (*(long *)at == -1) {
            break;
        }
    }
    CALL(0x20, LONG(s));
    note(0x53540002);
    for (i = 3; i < 8; i++) { /* C and on */
        note(CALL(0x0F, i));
    }
    note(0x53540003);
    note(i = CALL(0x3D, LONG("AUX"), 2));
    note(CALL(0x44, 0, i));
    note(CALL(0x3F, i, LONG(buffer), LONG(4)));
    note(*(long *)buffer);
    note(CALL(0x1B, 3));
    note(CALL(0x04));
    note(CALL(0x3E, i));
    note(CALL(0x3D, LONG("XNRTWO2"), 2));
    note(CALL(0x3D, LONG("XNRBAD"), 2));
    note(CALL(0x3D, LONG("XNRGONE"), 2));
    note(CALL(0x39, LONG("D:\\UNIT2")));
    note(CALL(0x36, 5, LONG(buffer)));
    note(CALL(0x37, LONG("XNRCHAR.X"), LONG(buffer)));
    note(CALL(0x29, LONG("XNRCHAR"), LONG(buffer)));
    finish();
}
