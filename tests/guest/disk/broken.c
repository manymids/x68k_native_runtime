/* Files whose clusters lead back to themselves, end too soon, or go on too long, and calls that the other guests leave out. */
#define MARKER 0x42524F4B /* BROK */
#define TABLE 20000
#include "../exec/common.h"
#include "disk.h"

static void link_to(int cluster, int to)
{
    int at = cluster / 2 * 3;
    raw(1, sector);
    if (cluster & 1) {
        sector[at + 1] = (sector[at + 1] & 0x0F) | to << 4;
        sector[at + 2] = to >> 4;
    } else {
        sector[at] = to;
        sector[at + 1] = (sector[at + 1] & 0xF0) | to >> 8;
    }
    CALL(0xF4, LONG(sector), 2, 1, 1);
}

static void once(int each, int times)
{
    long file = CALL(0x3D, LONG("B:\\ONE.TXT"), 0), at;

    note(file);
    while (times--) {
        for (at = 0; at < 8192; at++) bytes[at] = 0;
        note(CALL(0x3F, file, LONG(bytes), LONG((long)each)));
        note(sum(bytes, 8192));
    }
    note(CALL(0x42, file, LONG(0L), 1));
    note(shut(file));
}

static void size_to(long size)
{
    raw(5, sector);
    sector[28] = size;
    sector[29] = size >> 8;
    sector[30] = size >> 16;
    CALL(0xF4, LONG(sector), 2, 5, 1);
}

static void reads(int each)
{
    long file = CALL(0x3D, LONG("B:\\ONE.TXT"), 0), got, i;

    note(file);
    for (i = 0; i < 6; i++) {
        long at;
        for (at = 0; at < 8192; at++) bytes[at] = 0;
        got = CALL(0x3F, file, LONG(bytes), LONG((long)each));
        note(got);
        note(sum(bytes, 8192));
        if (got <= 0) break;
    }
    note(CALL(0x42, file, LONG(0L), 1));
    note(shut(file));
}

static unsigned char area[128];

static void dpb(void)
{
    int i;
    for (i = 0; i < 128; i++) area[i] = 0xCC;
    note(CALL(0x32, 2, LONG(area)));
    note(area[22] << 8 | area[23]);
}

int main(void)
{
    long file;
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    raw(0, sector);
    look();

    step(1); /* when _GETDPB says that the disk is in use */
    dpb(); note(CALL(0x0F, 2)); dpb();
    note(CALL(0x47, 2, LONG(area))); dpb();
    note(CALL(0x36, 2, LONG(area))); dpb();
    found("B:\\*.*"); dpb();
    file = make("B:\\ONE.TXT", 0x20); dpb(); /* clusters 2 to 5 */
    for (i = 0; i < 3500; i++) bytes[i] = i * 3 + (i >> 7);
    note(store(file, 3500)); dpb(); note(shut(file)); dpb(); look(); dpb();
    note(raw(1000, sector)); note(CALL(0xF4, LONG(sector), 2, 1000, 1)); dpb();

    step(2); /* attributes that change what an entry is */
    note(CALL(0x39, LONG("B:\\DIR")));
    for (i = 0; i < 8; i++) {
        static const int bits[] = {0x12, 0x20, 0x00, 0x30, 0x40, 0xFF, 0x18, 0x10};
        note(CALL(0x43, LONG("B:\\DIR"), bits[i])); note(CALL(0x43, LONG("B:\\DIR"), 0xFFFF));
        note(CALL(0x3D, LONG("B:\\DIR"), 0)); note(CALL(0x3D, LONG("B:\\DIR\\X"), 0));
        note(CALL(0x43, LONG("B:\\ONE.TXT"), bits[i])); note(CALL(0x43, LONG("B:\\ONE.TXT"), 0xFFFF));
        look();
    }
    note(CALL(0x43, LONG("B:\\ONE.TXT"), 0x20)); look();

    step(11); /* wildcards in the folders of a path */
    file = make("B:\\DAR", 0x20); note(shut(file));
    note(CALL(0x39, LONG("B:\\DUR"))); note(CALL(0x39, LONG("B:\\DUR\\SUB")));
    file = make("B:\\DUR\\ONLY", 0x20); note(shut(file)); file = make("B:\\DIR\\HERE", 0x20); note(shut(file));
    file = make("B:\\DUR\\SUB\\LOW", 0x20); note(shut(file));
    found("B:\\D?R\\*.*"); found("B:\\NONE\\*.*"); found("B:\\D?\\*.*"); found("B:\\DA?\\*.*");
    note(CALL(0x43, LONG("B:\\D?R\\HERE"), 0xFFFF)); note(CALL(0x43, LONG("B:\\D?R\\ONLY"), 0xFFFF));
    note(CALL(0x43, LONG("B:\\DU*\\S?B\\LOW"), 0xFFFF)); note(CALL(0x43, LONG("B:\\*\\S?B\\LOW"), 0xFFFF));
    note(CALL(0x43, LONG("B:\\D*\\HERE"), 0xFFFF)); note(CALL(0x43, LONG("B:\\*.*\\HERE"), 0xFFFF));
    note(CALL(0x43, LONG("B:\\DUR\\*\\LOW"), 0xFFFF)); note(CALL(0x43, LONG("B:\\DUR\\S*\\LOW"), 0xFFFF)); found("B:\\DUR\\?\\*.*");
    note(CALL(0x3D, LONG("B:\\D?R\\X"), 0)); note(CALL(0x3D, LONG("B:\\Z?\\X"), 0)); note(CALL(0x3D, LONG("B:\\DA?\\X"), 0));
    file = make("B:\\D?R\\NEW", 0x20); note(file); if (file >= 0) note(shut(file));
    note(CALL(0x39, LONG("B:\\D?R\\NEWDIR"))); note(CALL(0x56, LONG("B:\\D?R\\NEW"), LONG("B:\\DU?\\NEW")));
    note(CALL(0x41, LONG("B:\\DU?\\NEW"))); note(CALL(0x3A, LONG("B:\\D?R\\NEWDIR")));
    note(CALL(0x3B, LONG("B:\\D?R"))); note(CALL(0x3A, LONG("B:\\D?R"))); note(CALL(0x3B, LONG("B:\\DU?\\SUB")));
    note(CALL(0x3B, LONG("B:\\")));
    for (i = 0; i < 128; i++) area[i] = 0;
    /* _CURDIR has the pattern itself on M0, and the name on M3: not compared. */
    note(CALL(0x37, LONG("B:\\D?R\\HERE"), LONG(area))); for (i = 0; i < 88; i += 4) note(*(long *)(area + i));
    look();

    step(3); /* a seek to the end and past it */
    file = CALL(0x3D, LONG("B:\\ONE.TXT"), 2); note(file);
    note(CALL(0x42, file, LONG(3500), 0)); note(CALL(0x42, file, LONG(3501), 0));
    note(CALL(0x42, file, LONG(1), 2)); note(CALL(0x42, file, LONG(0L), 1)); note(shut(file));

    step(4); link_to(3, 3); reads(1024); reads(3500);
    /* A chain that ends too soon gives what it has. After that M0 asks on the screen. */
    step(5); link_to(3, 0xFFF); once(1000, 2); once(3500, 1);
    step(6); link_to(3, 4); size_to(9000); once(8000, 1);
    finish();
    return 0;
}
