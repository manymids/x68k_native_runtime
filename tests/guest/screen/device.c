/* Devices by their names: what _OPEN and _CREATE make of AUX, PRN, NUL and
   CON, and what a handle on one answers. The same file runs on M0 and on M3.
   $FE4 holds the address of the table, $FE8 its length, and $FE0 gets
   `DEVI`. */
#define MARKER 0x44455649
#define TABLE 4000
#include "../exec/common.h"

static char buffer[256];

static void mark(long number)
{
    note(0x53540000 | number);
}

static long control(int mode, long handle)
{
    return CALL(0x44, mode, handle);
}

/* What a handle is, and what it does with things a device has no use for. */
static void ask(long handle)
{
    long copy;

    note(handle);
    if (handle < 0) return;
    note(control(0, handle));
    note(control(6, handle));
    note(control(7, handle));
    note(CALL(0x44, 2, handle, LONG(buffer), LONG(16)));
    note(CALL(0x42, handle, LONG(0), 0));
    note(CALL(0x42, handle, LONG(5), 1));
    note(CALL(0x57, handle, LONG(0)));
    copy = CALL(0x45, handle);
    note(copy);
    note(control(0, copy));
    note(CALL(0x3E, copy));
    note(CALL(0x46, handle, 20));
    note(control(0, 20));
    note(CALL(0x3E, 20));
    note(CALL(0x3E, handle));
    note(control(0, handle));
}

int main(void)
{
    static const char *const names[] = {
        "AUX", "PRN", "NUL", "CON", "aux", "Nul", "NUL.TXT", "NUL.", " NUL", "NUL ", "A:NUL", "\\NUL",
        "A:\\NUL", "\\HERE\\NUL", "\\NONE\\NUL", "NULL", "NUL.TEXT", "LPT1", "COM1", "CLOCK$", "NUL1", "NUL.X", "Q:NUL", "D:NUL", "?UL", "NUL*",
        "NUL .TXT", "NUL. TXT", "NUL..TXT", "\\NUL\\X", "NUL\\X", "NUL .", "N UL", "AUX .X", "NUL. "};
    int i, mode;
    long handle;

    CALL(0x39, LONG("\\HERE"));
    for (i = 0; i < 35; i++) {
        mark(0x100 + i);
        for (mode = 0; mode < 4; mode++) ask(CALL(0x3D, LONG(names[i]), mode));
    }
    for (i = 0; i < 16; i++) {
        if (i == 15) break;
        mark(0x200 + i);
        ask(CALL(0x3C, LONG(names[i]), 0x20));
        ask(CALL(0x5B, LONG(names[i]), 0x20));
        note(CALL(0x43, LONG(names[i]), -1));
        note(CALL(0x41, LONG(names[i])));
        note(CALL(0x4E, LONG(buffer), LONG(names[i]), 0x20));
        note(CALL(0x3A, LONG(names[i])) < 0);
    }
    /* Nothing comes from NUL, and everything goes there, as its mode allows. */
    for (mode = 0; mode < 3; mode++) {
        mark(0x300 + mode);
        handle = CALL(0x3D, LONG("NUL"), mode);
        note(CALL(0x3F, handle, LONG(buffer), LONG(10)));
        note(CALL(0x40, handle, LONG("hello"), LONG(5)));
        note(CALL(0x40, handle, LONG("hello"), LONG(0)));
        note(CALL(0x3E, handle));
    }
    /* The five that are open from the start, and what AUX tells of itself. */
    for (i = 0; i < 5; i++) {
        mark(0x308 + i);
        note(control(0, i));
        for (mode = 0; mode < 256; mode++) buffer[mode] = 0x66;
        note(CALL(0x44, 2, i, LONG(buffer), LONG(16)));
        for (mode = 0; mode < 20; mode += 4) note(*(long *)(buffer + mode));
        note(CALL(0x42, i, LONG(0), 0));
        note(CALL(0x57, i, LONG(0)));
        note(control(6, i));
        note(control(7, i));
    }
    /* Console handles write to the screen, and other modes do not. */
    for (mode = 0; mode < 3; mode++) {
        mark(0x310 + mode);
        handle = CALL(0x3D, LONG("CON"), mode);
        note(CALL(0x40, handle, LONG("hello"), LONG(5)));
        note(CALL(0x23, 3, -1, -1) >> 16);
        note(CALL(0x3E, handle));
    }
    note(CALL(0x3A, LONG("\\HERE")));
    finish();
}
