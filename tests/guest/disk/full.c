/* A disk that fills up: a folder that grows, a full root, no cluster left, and
   where the next cluster is taken then. Drive B is blank. */
#define MARKER 0x46554C4C /* FULL */
#define TABLE 60000
#include "../exec/common.h"
#include "disk.h"

static char name[] = "B:\\S\\N00.TXT";

static char *numbered(int number, int below)
{
    name[2] = '\\';
    name[3] = 'S';
    name[4] = '\\';
    name[6] = '0' + number / 16 + (number / 16 > 9) * 7;
    name[7] = '0' + number % 16 + (number % 16 > 9) * 7;
    if (below) return name;
    name[2] = 'B';
    name[3] = ':';
    name[4] = '\\';
    return name + 2;
}

static void room(void)
{
    unsigned short words[4];
    note(CALL(0x36, 2, LONG(words)));
    note(words[0]);
}

static void whole(const char *path, long count)
{
    long file = make(path, 0x20);
    note(file);
    if (file < 0) return;
    note(store(file, count));
    note(CALL(0x42, file, LONG(0), 1));
    note(shut(file));
}

int main(void)
{
    static unsigned long area[20];
    long file, code;
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    raw(0, sector);
    look();
    for (i = 0; i < 1024 * 40; i++) bytes[i] = i * 3 + (i >> 9);

    step(1); /* A folder has 32 entries in a cluster. */
    note(CALL(0x39, LONG("B:\\S")));
    for (i = 0; i < 70; i++) {
        file = make(numbered(i, 1), 0x20);
        note(file);
        note(shut(file));
        if (i == 28 || i == 29 || i == 30 || i == 31) look();
    }
    look(); found("B:\\S\\*.*");
    step(2);
    for (i = 0; i < 70; i++) note(CALL(0x41, LONG(numbered(i, 1))));
    look(); room(); note(CALL(0x3A, LONG("B:\\S"))); look(); room();

    step(3); /* The root has 192. */
    for (i = 0; i < 200; i++) {
        file = make(numbered(i, 0), 0x20);
        if (file < 0 || i > 188) note(file);
        if (file >= 0) shut(file);
    }
    note(CALL(0x39, LONG("B:\\T"))); note(CALL(0x56, LONG("B:\\N00.TXT"), LONG("B:\\R.TXT"))); room();
    for (i = 0; i < 200; i++) CALL(0x41, LONG(numbered(i, 0)));
    room(); look();

    step(4); /* No cluster left. */
    for (i = 0; i < 40; i++) {
        file = make(numbered(i, 0), 0x20);
        note(file);
        if (file < 0) break;
        code = store(file, 40000);
        note(code); note(CALL(0x42, file, LONG(0), 1)); note(CALL(0x42, file, LONG(0), 2));
        if (code != 40000) { note(store(file, 40000)); note(store(file, 10)); note(shut(file)); break; }
        note(shut(file));
    }
    look(); room();
    whole("B:\\X.TXT", 10); look(); note(CALL(0x39, LONG("B:\\T"))); look();
    file = CALL(0x3D, LONG("B:\\N00.TXT"), 1); note(CALL(0x42, file, LONG(0), 2));
    note(store(file, 900)); note(store(file, 900)); note(CALL(0x42, file, LONG(0), 1)); note(shut(file));
    look(); room(); found("B:\\*.*");

    step(5); /* What is free then is found again. */
    note(CALL(0x41, LONG(numbered(3, 0)))); note(CALL(0x41, LONG(numbered(1, 0)))); look();
    whole("B:\\Y.TXT", 3000); look(); whole("B:\\Z.TXT", 50); look();
    note(CALL(0x41, LONG("B:\\Y.TXT"))); whole("B:\\Y.TXT", 3000); look(); room();

    step(6); /* What a file has when it grows and there is just enough. */
    file = make("B:\\Q.TXT", 0x20); note(file);
    for (i = 0; i < 100; i++) { code = store(file, 1024); if (code != 1024) break; }
    note(i); note(code); look(); note(shut(file)); room(); look();
    note(CALL(0x41, LONG("B:\\Q.TXT"))); look();
    (void)area;
    finish();
    return 0;
}
