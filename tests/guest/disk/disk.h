/* What the disk guests share: drive B below its files. */
#define FIRST_DATA 11
#define WATCHED 80

static unsigned char sector[1024] __attribute__((aligned(4)));
static unsigned char bytes[1024 * 40] __attribute__((aligned(4)));
static unsigned long known[WATCHED];
static unsigned char fat[2048], old_fat[2048];

static void step(int number) { note(0x53540000 + number); }

static long sum(const unsigned char *at, int count)
{
    unsigned long total = 0;
    while (count--) total = (total << 5 | total >> 27) + *at++;
    return total;
}

static long raw(long number, void *to) { return CALL(0xF3, LONG(to), 2, number, 1); }

static void entries(int all)
{
    int at, i;
    for (at = 0; at < 1024; at += 32) {
        if (!all && !sector[at]) break;
        for (i = 22; i < 26; i++) sector[at + i] = 0;
        if (!sector[at] ) continue;
        for (i = 0; i < 32; i += 4) note(*(long *)(sector + at + i));
    }
}

/* What the FAT has for a cluster. */
static long link(const unsigned char *table, int cluster)
{
    int pair = table[cluster * 3 / 2] | table[cluster * 3 / 2 + 1] << 8;
    return cluster & 1 ? pair >> 4 : pair & 0xFFF;
}

/* What is on the disk now. */
static void look(void)
{
    int i;
    unsigned long now;
    raw(1, fat); raw(2, fat + 1024);
    for (i = 0; i < 1240; i++) {
        long cell = link(fat, i);
        if (cell != link(old_fat, i)) note(0x40000000 | (long)i << 12 | cell);
    }
    for (i = 0; i < 2048; i++) old_fat[i] = fat[i];
    note(raw(3, sector)); note(sum(sector, 1024)); note(raw(4, sector)); note(sum(sector, 1024));
    raw(5, sector);
    entries(1);
    for (i = 0; i < WATCHED; i++) {
        raw(FIRST_DATA + i, sector);
        if ((sector[0] == '.' && sector[1] == ' ') || (sector[8] == 'T' && sector[9] == 'X' && sector[10] == 'T')) {
            now = 0;
            entries(1);
        } else {
            now = sum(sector, 1024);
        }
        if (now != known[i]) { note(i); note(now); known[i] = now; }
    }
    note(-1);
}

static long make(const char *name, int attribute) { return CALL(0x3C, LONG(name), attribute); }
static long store(long file, long count) { return CALL(0x40, file, LONG(bytes), LONG(count)); }
static long shut(long file) { return CALL(0x3E, file); }

static void found(const char *pattern)
{
    static unsigned char buffer[64];
    long code = CALL(0x4E, LONG(buffer), LONG(pattern), 0x3F);
    int i;
    while (code >= 0) {
        note(buffer[21]);
        note(buffer[26] << 24 | buffer[27] << 16 | buffer[28] << 8 | buffer[29]);
        for (i = 0; buffer[30 + i]; i++) { }
        note(i);
        note(sum(buffer + 30, i));
        code = CALL(0x4F, LONG(buffer));
    }
    note(code);
}
