/* The S1 programs on files of known content (reports/p4-s1.md). One program
   for each build, by PROGRAM. The same file runs on M0 and on M3; the S1
   programs are the user's own, in \BIN of drive A, and are not in the
   repository.

   Each case keeps the exit code and what the program wrote to handles 1 and
   2. At the end every file below \S1 is kept: name, attributes, date, size
   and a sum of its bytes. $FE4 holds the address of the
   table, $FE8 its length, and $FE0 gets `S1..` at the end. */
#define MARKER 0x53312E2E
#include "../exec/common.h"

#ifndef PROGRAM
#define PROGRAM 0
#endif

struct it {
    const char *args;
    const char *input;
};

static const char *const names[] = {"ATTRIB", "COPYALL", "MOVE", "TREE", "WHERE", "FIND", "SORT", "MORE", "FC", "BIND"};

#if PROGRAM == 0
static const struct it cases[] = {{"A.TXT", 0}, {"+r A.TXT", 0}, {"A.TXT", 0}, {"-r A.TXT", 0}, {"+h B.TXT", 0}, {"*.*", 0}, {"+r +h D1\\*.*", 0}, {"D1\\*.*", 0}, {"NONE.TXT", 0}, {"", 0}, {"+z A.TXT", 0}, {"A?.TXT", 0}};
#elif PROGRAM == 1
static const struct it cases[] = {{"A.TXT B:\\", 0}, {"/v *.TXT B:\\", 0}, {"*.TXT B:\\", 0}, {"D1 B:\\", 0}, {"/d D1\\*.* B:\\D3\\", 0}, {"/t *.TXT B:\\", 0}, {"/n *.* B:\\", 0}, {"/u low.txt B:\\UP\\", 0}, {"E1.X B:\\NEW.X", 0}, {"NONE.TXT B:\\", 0}, {"A.TXT D2\\", 0}, {"A.TXT", 0}, {"/c A.TXT B:\\", 0}, {"", 0}};
#elif PROGRAM == 2
static const struct it cases[] = {{"D1 D2", 0}, {"D2\\X.TXT D1", 0}, {"D1 D1", 0}, {"NONE D2", 0}, {"D2 NONE", 0}, {"Q:\\ D2", 0}, {"", 0}};
#elif PROGRAM == 3
static const struct it cases[] = {{"\\S1", 0}, {"/f \\S1", 0}, {"/f D1", 0}, {"NOWHERE", 0}, {"/z", 0}};
#elif PROGRAM == 4
static const struct it cases[] = {{"X.TXT", 0}, {"/f *.TXT", 0}, {"/f A?.*", 0}, {"NONE.*", 0}, {"", 0}};
#elif PROGRAM == 5
static const struct it cases[] = {{"\"pear\" A.TXT", 0}, {"\"pear\" *.TXT", 0}, {"/n \"pear\" A.TXT", 0}, {"/f \"a\" *.TXT", 0}, {"/l \"PEAR\" A.TXT", 0}, {"/v \"pear\" A.TXT", 0}, {"/c \"pear\" *.TXT", 0}, {"'cherry p' B.TXT", 0}, {"pear A.TXT", 0}, {"\"\x8a\xbf\" *.TXT", 0}, {"\"pear\"", "A.TXT"}, {"/c /l \"P\"", "B.TXT"}, {"\"x\" NONE.TXT", 0}, {"", 0}};
#elif PROGRAM == 6
static const struct it cases[] = {{"A.TXT", 0}, {"/r A.TXT", 0}, {"/i A.TXT", 0}, {"/k3 A.TXT", 0}, {"/k6 /r B.TXT", 0}, {"", "A.TXT"}, {"/r /i", "B.TXT"}, {"NONE.TXT", 0}, {"/q A.TXT", 0}, {"LONG.TXT", 0}};
#elif PROGRAM == 7
static const struct it cases[] = {{"A.TXT", 0}, {"LONG.TXT", 0}, {"B.TXT", 0}, {"", "A.TXT"}, {"NONE.TXT", 0}};
#elif PROGRAM == 8
static const struct it cases[] = {{"A.TXT B.TXT", 0}, {"/n A.TXT B.TXT", 0}, {"/c A.TXT B.TXT", 0}, {"/b A.TXT B.TXT", 0}, {"/w A.TXT W.TXT", 0}, {"A.TXT A.TXT", 0}, {"/b LONG.TXT A.TXT", 0}, {"A.TXT NONE.TXT", 0}, {"", 0}};
#else
static const struct it cases[] = {{"/o BOUND.X E1.X E2.X", 0}, {"/l BOUND.X", 0}, {"/x BOUND.X E2.X", 0}, {"/d BOUND.X E1.X", 0}, {"/l BOUND.X", 0}, {"BOUND.X E1.X", 0}, {"/l BOUND.X", 0}, {"/l E1.X", 0}, {"/o N.X NONE.X", 0}, {"/l A.TXT", 0}, {"", 0}};
#endif

static unsigned char text[16384];
static char path[200];

/* Text as longs, a length first. */
static void keep(const unsigned char *at, long length)
{
    unsigned long word = 0;
    long i;

    note(length);
    for (i = 0; i < length; i++) {
        unsigned char c = at[i];

        word = word << 8 | c;
        if ((i & 3) == 3) {
            note(word);
        }
    }
    if (length & 3) {
        note(word << (4 - (length & 3)) * 8);
    }
}

static void run(const struct it *one)
{
    static unsigned char line[130];
    static char program[40];
    const char *name = names[PROGRAM];
    long out, in = -1, length, h;
    int i, n = 0;

    for (i = 0; "A:\\BIN\\"[i]; i++) {
        program[n++] = "A:\\BIN\\"[i];
    }
    for (i = 0; name[i]; i++) {
        program[n++] = name[i];
    }
    program[n++] = '.';
    program[n++] = 'X';
    program[n] = 0;
    for (i = 0; one->args[i]; i++) {
        line[i + 1] = one->args[i];
    }
    line[0] = i;
    line[i + 1] = 0;

    out = CALL(0x3C, LONG("\\OUT"), 0x20);
    CALL(0x46, out, 1);
    CALL(0x46, out, 2);
    CALL(0x3E, out);
    if (one->input) {
        in = CALL(0x3D, LONG(one->input), 0);
        CALL(0x46, in, 0);
        CALL(0x3E, in);
    }
    W32(0xFEC) = 1000;                            /* the host may send its keys */
    exec(0, program, line, 0);
    /* Closing the first handles gives them back to their devices. */
    CALL(0x3E, 0);
    CALL(0x3E, 1);
    CALL(0x3E, 2);
    note(0x43415345);                             /* CASE */
    note(regs[0]);
    h = CALL(0x3D, LONG("\\OUT"), 0);
    length = CALL(0x3F, h, LONG(text), LONG((long)sizeof text));
    CALL(0x3E, h);
    CALL(0x41, LONG("\\OUT"));
    keep(text, length);
    CALL(0x3B, LONG("\\S1"));
}

static void file(const char *name, const void *bytes, long count, unsigned long date)
{
    long h = CALL(0x3C, LONG(name), 0x20);

    CALL(0x40, h, LONG(bytes), LONG(count));
    CALL(0x57, h, LONG(date));
    CALL(0x3E, h);
}

static void line_file(const char *name, const char *lines, unsigned long date)
{
    long n;

    for (n = 0; lines[n]; n++) {
    }
    file(name, lines, n, date);
}

/* Every file below the folder in `path`, in the order of names. */
static void tree(int end)
{
    char last[24];
    int i;

    last[0] = 0;
    for (;;) {
        unsigned char found[60], best[60];
        long r;
        int have = 0;

        path[end] = '\\';
        path[end + 1] = '*';
        path[end + 2] = '.';
        path[end + 3] = '*';
        path[end + 4] = 0;
        for (r = CALL(0x4E, LONG(found), LONG(path), 0x37); r >= 0; r = CALL(0x4F, LONG(found))) {
            int k;

            if (found[30] == '.') {
                continue;
            }
            for (k = 0; last[k] && found[30 + k] == (unsigned char)last[k]; k++) {
            }
            if (found[30 + k] <= (unsigned char)last[k]) {
                continue;
            }
            for (k = 0; have && found[30 + k] && found[30 + k] == best[30 + k]; k++) {
            }
            if (!have || found[30 + k] < best[30 + k]) {
                for (i = 0; i < 60; i++) {
                    best[i] = found[i];
                }
                have = 1;
            }
        }
        if (!have) {
            return;
        }
        for (i = 0; (last[i] = best[30 + i]) != 0; i++) {
            path[end + 1 + i] = last[i];
        }
        path[end + 1 + i] = 0;
        note(0x46494C45);                         /* FILE */
        keep((unsigned char *)path, end + 1 + i);
        note(best[21]);
        if (best[21] & 0x10) {
            tree(end + 1 + i);
        } else {
            unsigned long sum = 0;
            long h, n, k;

            /* What is written now has the time of the writing. */
            note(best[24] << 8 | best[25]);
            h = CALL(0x3D, LONG(path), 0);
            for (n = 0; (k = CALL(0x3F, h, LONG(text), LONG((long)sizeof text))) > 0; n += k) {
                long j;

                for (j = 0; j < k; j++) {
                    sum = sum * 33 + text[j];
                }
            }
            CALL(0x3E, h);
            note(n);
            note(sum);
        }
    }
}

#define DATE 0x14216000UL                         /* 1990-01-01 12:00 */

int main(void)
{
    static const char fruit[] = "pear 3\r\nApple 1\r\nfig 20\r\nbanana\r\npear 1\r\n\r\ncherry pear\r\n";
    int i, n;

    me = dos(0x51, 0, 0) - 16;
    CALL(0x39, LONG("\\S1"));
    CALL(0x3B, LONG("\\S1"));
    /* In the order of their names: what lists a folder shows the order of the
       disk on M0, and that of names on M3 (FS-003). */
    line_file("A.TXT", fruit, DATE);
    line_file("B.TXT", "pear 3\r\nAPPLE 1\r\nfig 21\r\nbanana\r\nkiwi\r\npear 1\r\n\r\ncherry pear\r\n\x8a\xbf\x8e\x9a\r\n", DATE + 0x210000);
    CALL(0x39, LONG("D1"));
    CALL(0x39, LONG("D1\\IN"));
    line_file("D1\\IN\\Z.TXT", "z\r\n", DATE);
    line_file("D1\\X.TXT", "x in d1\r\npear\r\n", DATE);
    line_file("D1\\Y.DAT", "y", DATE);
    CALL(0x39, LONG("D2"));
    file("E1.X", child_x, child_end - child_x, DATE);
    file("E2.X", child_x, child_end - child_x, DATE + 0x210000);
    for (i = n = 0; i < 60; i++) {
        int k;

        for (k = 0; k < 3 + i % 7; k++) {
            text[n++] = 'a' + (i * 11 + k * 5) % 26;
        }
        text[n++] = '\r';
        text[n++] = '\n';
    }
    file("LONG.TXT", text, n, DATE);
    line_file("W.TXT", "pear  3\r\nApple\t1\r\nfig 20\r\nbanana \r\npear 1\r\n\r\ncherry   pear\r\n", DATE);
    line_file("low.txt", "low\r\n", DATE);

    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        run(&cases[i]);
    }
    path[0] = '\\';
    path[1] = 'S';
    path[2] = '1';
    tree(3);
#if PROGRAM == 1
    path[0] = 'B';
    path[1] = ':';
    tree(2);
#endif
    finish();
}
