/* Sectors of drive B, and what the drive says of itself. */
#define MARKER 0x52415744 /* RAWD */
#define TABLE 20000
#include "../exec/common.h"
#include "disk.h"

#define HIGH(x) ((unsigned long)(x) >> 16 | 0x8000), ((unsigned long)(x) & 0xFFFF)
static void put_raw(long number) { note(CALL(0xF4, LONG(sector), 2, number, 1)); }

int main(void)
{
    static unsigned char area[128];
    long file;
    int i, at;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    raw(0, sector);
    look();

    step(1); /* _GETDPB, _DRVCTRL */
    for (i = 0; i < 128; i++) area[i] = 0xCC;
    note(CALL(0x32, 2, LONG(area)));
    *(long *)(area + 18) = 0; /* the driver of M0 */
    for (i = 0; i < 128; i += 4) note(*(long *)(area + i));
    note(CALL(0x32, 9, LONG(area)));
    note(CALL(0x0F, 2)); note(CALL(0x0F, 9));

    step(2); /* What is written below the files, they see. */
    whole_file: file = make("B:\\ONE.TXT", 0x20);
    for (i = 0; i < 2000; i++) bytes[i] = i;
    note(store(file, 2000)); note(shut(file)); look();
    note(raw(5, sector)); sector[0] = 'T'; sector[1] = 'W'; sector[2] = 'O'; put_raw(5); look(); found("B:\\*.*");
    note(raw(12, sector)); for (i = 0; i < 8; i++) sector[i] = 0x55; put_raw(12);
    file = CALL(0x3D, LONG("B:\\TWO.TXT"), 0); note(file);
    note(CALL(0x42, file, LONG(1020), 0)); note(CALL(0x3F, file, LONG(area), LONG(16)));
    for (i = 0; i < 16; i += 4) note(*(long *)(area + i));
    note(shut(file));
    note(raw(1, sector));
    for (at = 3 * 100; at < 3 * 200; at++) sector[at] = 0xFF;
    put_raw(1); note(CALL(0x36, 2, LONG(area))); note(*(long *)area);

    step(3); /* Several at once, none, and the last. */
    for (i = 0; i < 3072; i++) bytes[i] = i * 5 + (i >> 8);
    note(CALL(0xF4, LONG(bytes), 2, 1229, 3));
    for (i = 0; i < 3072; i++) bytes[i] = 0;
    note(CALL(0xF3, LONG(bytes), 2, 1229, 3)); note(sum(bytes, 3072));
    note(raw(1231, sector)); note(sum(sector, 1024));
    note(CALL(0xF3, LONG(bytes), 2, 1000, 0));
    note(CALL(0xF3, LONG(bytes), 9, 1, 1));
    /* The form with bit 31, whose sector and count are long. */
    for (i = 0; i < 3072; i++) bytes[i] = 0;
    note(CALL(0xF3, HIGH(bytes), 2, LONG(1229), LONG(3))); note(sum(bytes, 3072));
    bytes[0] = 0x77;
    note(CALL(0xF4, HIGH(bytes), 2, LONG(1231), LONG(1)));
    note(raw(1231, sector)); note(sum(sector, 1024));

    step(4); /* A volume name, and names as they stand in the root. */
    file = make("B:\\VOL", 8); note(file); if (file >= 0) note(shut(file)); look(); found("B:\\*.*");
    note(CALL(0x43, LONG("B:\\VOL"), 0xFFFF)); note(CALL(0x3D, LONG("B:\\VOL"), 0)); note(CALL(0x41, LONG("B:\\VOL")));
    found("B:\\*.*");
    file = make("B:\\VOL2", 0x28); note(file); if (file >= 0) note(shut(file)); look();
    if (0) goto whole_file;
    finish();
    return 0;
}
