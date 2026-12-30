/* Files on a disk of its own, drive B, and what they leave in its sectors.
   After each step the disk is read below the files, with _DISKRED: the two
   FATs, the root and what changed in the data. Times are left out, because
   the clocks differ. $FE4 holds the address of the table, $FE8 its length,
   and $FE0 gets `DISK`. */
#define MARKER 0x4449534B
#define TABLE 40000
#include "../exec/common.h"

#include "disk.h"

static void whole(const char *name, int number, long count)
{
    long file = make(name, 0x20);
    int i;
    note(file);
    for (i = 0; i < 1024 * 40; i++) bytes[i] = i * 7 + (i >> 8) + number;
    note(store(file, count));
    note(shut(file));
}

int main(void)
{
    long file, second;
    int i;
    unsigned short room[4];

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;

    step(1);
    note(CALL(0x36, 2, LONG(room)));
    for (i = 0; i < 4; i++) note(room[i]);
    note(CALL(0x0F, 2));
    raw(0, sector);
    look();

    step(2); /* A file while it is open, and closed. */
    file = make("B:\\A.TXT", 0x20); note(file);
    look();
    for (i = 0; i < 100; i++) bytes[i] = 'a' + i % 26;
    note(store(file, 10)); look(); found("B:\\*.*");
    note(store(file, 90)); note(shut(file)); look(); found("B:\\*.*");

    step(3); whole("B:\\B.BIN", 3, 3000); look();
    step(4); note(CALL(0x39, LONG("B:\\SUB"))); look();
    step(5); whole("B:\\SUB\\LongName1234567.Txt", 5, 2048); look(); found("B:\\SUB\\*.*");
    step(6); note(CALL(0x41, LONG("B:\\A.TXT"))); look();
    step(7); whole("B:\\C.TXT", 7, 1500); look();
    step(8); note(CALL(0x56, LONG("B:\\C.TXT"), LONG("B:\\SUB\\D.TXT"))); look();
    note(CALL(0x56, LONG("B:\\SUB"), LONG("B:\\DIR"))); look();
    step(9); note(CALL(0x43, LONG("B:\\B.BIN"), 0x27)); look();
    note(CALL(0x43, LONG("B:\\B.BIN"), 0xFFFF)); note(CALL(0x41, LONG("B:\\B.BIN")));
    note(CALL(0x43, LONG("B:\\B.BIN"), 0x20)); look();

    step(10); /* Longer, then shorter. */
    file = CALL(0x3D, LONG("B:\\B.BIN"), 2); note(file);
    note(CALL(0x42, file, LONG(0), 2)); note(store(file, 200)); look();
    note(CALL(0x42, file, LONG(1024), 0)); note(store(file, 0)); look();
    note(shut(file)); look();

    step(11); note(CALL(0x3A, LONG("B:\\DIR")));
    note(CALL(0x41, LONG("B:\\DIR\\D.TXT"))); note(CALL(0x41, LONG("B:\\DIR\\LongName1234567.Txt")));
    look(); note(CALL(0x3A, LONG("B:\\DIR"))); look();

    step(12); /* Two openings of one file. */
    file = make("B:\\E.TXT", 0x20); second = CALL(0x3D, LONG("B:\\E.TXT"), 0); note(file); note(second);
    note(store(file, 1100)); note(CALL(0x3F, second, LONG(sector), LONG(1000)));
    note(CALL(0x42, second, LONG(0), 2)); look();
    note(shut(second)); look(); note(shut(file)); look();

    step(13); /* Below the files, and the files see it. */
    file = make("B:\\F.TXT", 0x20); note(store(file, 1024)); note(shut(file)); look();
    for (i = 0; i < WATCHED; i++) {
        raw(FIRST_DATA + i, sector);
        if (sector[0] == bytes[0] && sector[1] == bytes[1] && known[i] == (unsigned long)sum(sector, 1024)) note(i);
    }
    note(CALL(0x36, 2, LONG(room)));
    for (i = 0; i < 4; i++) note(room[i]);
    found("B:\\*.*");

    step(14); /* Empty files, sizes of whole clusters, and what is taken next. */
    file = make("B:\\G.TXT", 0); note(shut(file)); look();
    file = CALL(0x3D, LONG("B:\\G.TXT"), 1); note(store(file, 1)); note(shut(file)); look();
    file = make("B:\\G.TXT", 0x20); look(); note(shut(file)); look();
    for (i = 0; i < 3; i++) { whole("B:\\H.TXT", i, 1024L << i); look(); }
    whole("B:\\H.TXT", 9, 1); look();
    note(CALL(0x41, LONG("B:\\E.TXT"))); note(CALL(0x41, LONG("B:\\B.BIN")));
    whole("B:\\I.TXT", 4, 5000); look();
    note(CALL(0x39, LONG("B:\\NEXT"))); look();
    note(CALL(0x39, LONG("B:\\NEXT\\BELOW"))); look();

    step(15); /* Names. */
    whole("B:\\\xE5\x40.TXT", 1, 5); whole("B:\\\xE5\xAA\xB1", 1, 5); look(); found("B:\\*.*");
    note(CALL(0x41, LONG("B:\\\xE5\x40.TXT"))); look();

    step(16); /* Deleted while open, and written then. */
    file = make("B:\\J.TXT", 0x20); note(store(file, 2000)); note(shut(file));
    file = CALL(0x3D, LONG("B:\\J.TXT"), 2); note(CALL(0x41, LONG("B:\\J.TXT"))); look();
    note(CALL(0x42, file, LONG(1), 0)); note(CALL(0x3F, file, LONG(sector), LONG(8)));
    note(*(long *)sector); look(); note(shut(file)); look();

    step(17); /* Made read-only, or hidden. */
    file = make("B:\\K.TXT", 1); note(file); note(store(file, 10)); note(shut(file)); look();
    note(CALL(0x3D, LONG("B:\\K.TXT"), 1)); note(make("B:\\K.TXT", 0x20)); note(CALL(0x5B, LONG("B:\\K.TXT"), 0x20));
    file = make("B:\\L.TXT", 6); note(file); note(shut(file)); note(make("B:\\L.TXT", 0x20)); note(CALL(0x41, LONG("B:\\L.TXT")));
    note(CALL(0x43, LONG("B:\\NEXT"), 0x12)); note(CALL(0x43, LONG("B:\\NEXT"), 0xFFFF)); note(CALL(0x43, LONG("B:\\NEXT"), 0x11));
    note(CALL(0x3A, LONG("B:\\NEXT\\BELOW"))); note(CALL(0x3A, LONG("B:\\NEXT"))); look();

    step(18); /* Written over in the middle, across clusters. */
    file = CALL(0x3D, LONG("B:\\I.TXT"), 2); note(CALL(0x42, file, LONG(1000), 0));
    for (i = 0; i < 100; i++) bytes[i] = i;
    note(store(file, 100)); look(); note(CALL(0x3F, file, LONG(sector), LONG(8))); note(*(long *)sector); note(shut(file)); look();
    file = CALL(0x3D, LONG("B:\\I.TXT"), 2); note(store(file, 0)); look(); note(shut(file)); look();
    finish();
    return 0;
}
