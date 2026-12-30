/* Files on a part of a hard disk, and what they leave in its sectors.
   Built twice: for drive B, whose FAT has 16 bits (HARD), and with -DNARROW
   for drive C, whose FAT has 12 bits (HRDN). The parts are those of tools/oracle/hard_disk.py. */
#define TABLE 60000
#ifdef NARROW
#define MARKER 0x4852444E /* HRDN */
#define D "C:"
#define NUMBER 3
#define FATS_AT 1
#define FAT_SIZE 5
#define SECTORS 3000
#define CLUSTER 1024
#else
#define MARKER 0x48415244 /* HARD */
#define D "B:"
#define NUMBER 2
#define FATS_AT 1
#define FAT_SIZE 10
#define SECTORS 5000
#define CLUSTER 1024
#endif
#define ROOT_AT (FATS_AT + 2 * FAT_SIZE)
#define FIRST_DATA (ROOT_AT + 16)
#define WATCHED 100
#include "../exec/common.h"

static unsigned char sector[1024] __attribute__((aligned(4)));
static unsigned char bytes[1024 * 60] __attribute__((aligned(4)));
static unsigned short fat[FAT_SIZE * 512], old_fat[FAT_SIZE * 512];
static unsigned long known[WATCHED];
static unsigned char area[128] __attribute__((aligned(4)));

static void step(int number) { note(0x53540000 + number); }

static long sum(const unsigned char *at, long count)
{
    unsigned long total = 0;
    while (count--) total = (total << 5 | total >> 27) + *at++;
    return total;
}

static long raw(long number, void *to) { return CALL(0xF3, LONG(to), NUMBER, number, 1); }
static long put_raw(long number, void *from) { return CALL(0xF4, LONG(from), NUMBER, number, 1); }

/* Entries of a folder without their times. */
static void entries(void)
{
    int at, i;
    for (at = 0; at < 1024; at += 32) {
        for (i = 22; i < 26; i++) sector[at + i] = 0;
        if (!sector[at]) continue;
        for (i = 0; i < 32; i += 4) note(*(long *)(sector + at + i));
    }
}

/* What has changed on the disk. */
static void look(void)
{
    int i;
    for (i = 0; i < FAT_SIZE; i++) raw(FATS_AT + i, fat + i * 512);
    for (i = 0; i < FAT_SIZE * 512; i++) {
        if (fat[i] != old_fat[i]) { note((long)i << 16 | fat[i]); old_fat[i] = fat[i]; }
    }
    for (i = 0; i < FAT_SIZE; i++) { raw(FATS_AT + FAT_SIZE + i, sector); note(sum(sector, 1024)); }
    raw(ROOT_AT, sector);
    entries();
    for (i = 0; i < WATCHED; i++) {
        unsigned long now;
        raw(FIRST_DATA + i, sector);
        if ((sector[0] == '.' && sector[1] == ' ') || (sector[8] == 'T' && sector[9] == 'X' && sector[10] == 'T')) {
            entries();
            continue;
        }
        now = sum(sector, 1024);
        if (now != known[i]) { note(i); note(now); known[i] = now; }
    }
    note(-1);
}

static long make(const char *name) { return CALL(0x3C, LONG(name), 0x20); }
static long store(long file, long count) { return CALL(0x40, file, LONG(bytes), LONG(count)); }
static long shut(long file) { return CALL(0x3E, file); }
static long seek(long file, long to, int from) { return CALL(0x42, file, LONG(to), from); }

static void room(void)
{
    unsigned short four[4];
    int i;
    note(CALL(0x36, NUMBER, LONG(four)));
    for (i = 0; i < 4; i++) note(four[i]);
}

static void runs(const char *name)
{
    int i;
    for (i = 0; i < 128; i++) area[i] = 0xCC;
    note(CALL(0x17, LONG(name), LONG(area)));
    for (i = 0; i < 64; i += 4) note(*(long *)(area + i));
    note(CALL(0x17, LONG(name), LONG((unsigned long)area | 0x80000000), 64));
    for (i = 0; i < 64; i += 4) note(*(long *)(area + i));
}

static void found(const char *pattern)
{
    static unsigned char buffer[64];
    long code = CALL(0x4E, LONG(buffer), LONG(pattern), 0x3F);
    int i;
    while (code >= 0) {
        note(buffer[21]);
        note(buffer[26] << 24 | buffer[27] << 16 | buffer[28] << 8 | buffer[29]);
        for (i = 0; buffer[30 + i]; i++) { }
        note(sum(buffer + 30, i));
        code = CALL(0x4F, LONG(buffer));
    }
    note(code);
}

static void read_back(const char *name, long each)
{
    long file = CALL(0x3D, LONG(name), 0), got;
    int i;
    note(file);
    for (i = 0; i < 70; i++) {
        note(got = CALL(0x3F, file, LONG(bytes), LONG(each)));
        if (got <= 0) break;
        note(sum(bytes, got));
    }
    note(seek(file, 0, 1));
    note(shut(file));
}

static void parameters(void)
{
    int i;
    for (i = 0; i < 128; i++) area[i] = 0xCC;
    note(CALL(0x32, NUMBER, LONG(area)));
    *(long *)(area + 18) = *(long *)(area + 24) = 0; /* the driver of M0, and its next block */
    for (i = 0; i < 100; i += 4) note(*(long *)(area + i));
}

/* Files made again: in capitals, and where an entry before them is free. */
static void again(void)
{
    static const char *const names[] = {D "\\One.Txt", D "\\Two.Txt", D "\\Three.Txt"};
    long file, second;
    int i;
    for (i = 0; i < 3; i++) { file = make(names[i]); note(store(file, 2500)); note(shut(file)); }
    look(); note(CALL(0x43, LONG(D "\\Two.Txt"), 0x22));
    file = make(D "\\TWO.TXT"); note(file); look(); note(shut(file)); note(CALL(0x43, LONG(D "\\Two.Txt"), 0xFFFF));
    note(CALL(0x41, LONG(D "\\ONE.TXT"))); file = make(D "\\THREE.TXT"); look(); note(store(file, 1024)); note(shut(file)); look();
    second = CALL(0x3D, LONG(D "\\three.txt"), 0); file = make(D "\\Three.Txt"); note(second); note(file);
    if (file >= 0) { note(store(file, 100)); note(shut(file)); }
    /* To read from the one that is gone, M0 asks on the screen. */
    if (second >= 0) note(shut(second));
    found(D "\\*.*"); look();
    note(CALL(0x41, LONG(D "\\TWO.TXT"))); note(CALL(0x41, LONG(D "\\THREE.TXT"))); look();
}

int main(void)
{
    static const unsigned char order[] = {0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 9, 16, 0xFF, 1, 0};
    long file, second;
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;

    step(1); /* what the drive says of itself */
    for (i = 0; i < (int)sizeof order; i++) note(CALL(0x0F, order[i] << 8 | NUMBER));
    /* Before _DRVCTRL the last word of _GETDPB, where the current folder is,
       is -1 on M0. M3 has 0 from the start. */
    parameters(); room(); look();

    step(2); /* files of some sizes, one of them over many clusters */
    for (i = 0; i < 1024 * 60; i++) bytes[i] = i * 7 + (i >> 8);
    file = make(D "\\A.TXT"); note(file); look(); note(store(file, 10)); note(shut(file)); look();
    file = make(D "\\LongName1234567.Bin"); note(store(file, CLUSTER * 3)); note(shut(file)); look();
    file = make(D "\\BIG.BIN"); for (i = 0; i < 6; i++) note(store(file, 61000)); note(store(file, 1)); note(shut(file));
    look(); room(); runs(D "\\BIG.BIN"); runs(D "\\A.TXT"); found(D "\\*.*");
    read_back(D "\\BIG.BIN", 6000); read_back(D "\\LongName1234567.Bin", 1000);
    parameters();

    step(3); /* folders, and one that grows */
    note(CALL(0x39, LONG(D "\\SUB"))); look();
    for (i = 0; i < 70; i++) {
        static char name[] = D "\\SUB\\F00";
        name[8] = '0' + i / 10; name[9] = '0' + i % 10;
        file = make(name); if (i % 9 == 0) note(store(file, 100 * i)); note(shut(file));
    }
    look(); runs(D "\\SUB"); found(D "\\SUB\\*.*");
    note(CALL(0x3A, LONG(D "\\SUB")));
    for (i = 0; i < 70; i += 2) {
        static char name[] = D "\\SUB\\F00";
        name[8] = '0' + i / 10; name[9] = '0' + i % 10;
        note(CALL(0x41, LONG(name)));
    }
    look(); note(CALL(0x39, LONG(D "\\SUB\\LOW"))); note(CALL(0x56, LONG(D "\\A.TXT"), LONG(D "\\SUB\\LOW\\D.TXT")));
    note(CALL(0x56, LONG(D "\\SUB"), LONG(D "\\DIR"))); look(); found(D "\\DIR\\*.*");

    step(4); /* longer, shorter, again, gone */
    file = CALL(0x3D, LONG(D "\\BIG.BIN"), 2); note(file);
    note(seek(file, 100000, 0)); note(store(file, 5000)); note(seek(file, 0, 2)); note(store(file, 3000)); look();
    note(seek(file, CLUSTER * 20, 0)); note(store(file, 0)); look(); note(shut(file)); look();
    file = make(D "\\LongName1234567.Bin"); look(); note(store(file, 5000)); note(shut(file)); look();
    note(CALL(0x41, LONG(D "\\BIG.BIN"))); look(); room();
    file = make(D "\\E.TXT"); second = CALL(0x3D, LONG(D "\\E.TXT"), 0); note(file); note(second);
    note(store(file, 5000)); note(CALL(0x3F, second, LONG(sector), LONG(1000L))); note(seek(second, 0, 2)); look();
    note(shut(second)); look(); note(shut(file)); look();
    note(CALL(0x43, LONG(D "\\E.TXT"), 0x27)); note(CALL(0x41, LONG(D "\\E.TXT"))); note(CALL(0x43, LONG(D "\\E.TXT"), 0x20)); look();

    step(7); again();

    step(5); /* below the files */
    note(raw(SECTORS - 1, sector)); note(sum(sector, 1024));
    for (i = 0; i < 1024; i++) sector[i] = i * 3;
    note(put_raw(SECTORS - 1, sector)); for (i = 0; i < 1024; i++) sector[i] = 0;
    note(raw(SECTORS - 1, sector)); note(sum(sector, 1024));
    note(CALL(0xF4, LONG((unsigned long)bytes | 0x80000000), NUMBER, LONG(4000L % SECTORS), LONG(3L)));
    note(CALL(0xF3, LONG((unsigned long)bytes | 0x80000000), NUMBER, LONG(4001L % SECTORS), LONG(2L))); note(sum(bytes, 2048));
    note(raw(ROOT_AT, sector)); sector[0] = 'Q'; note(put_raw(ROOT_AT, sector)); found(D "\\*.*");
    file = CALL(0x3C, LONG(D "\\VOLUME"), 8); note(file); if (file >= 0) note(shut(file)); look();
    parameters();

    step(6); /* a full disk */
    file = make(D "\\FULL.BIN");
    for (i = 0; i < 1024 * 60; i++) bytes[i] = i;
    for (i = 0; i < 120; i++) { long done = store(file, 61000); if (done != 61000) { note(i); note(done); break; } }
    note(store(file, 10)); room(); note(shut(file)); look();
    note(make(D "\\MORE.TXT")); note(CALL(0x39, LONG(D "\\MORE"))); look();
    note(CALL(0x41, LONG(D "\\FULL.BIN"))); room(); look();
    finish();
    return 0;
}
