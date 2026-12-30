/* What Human68k takes as a name, and what protects a file (T-DOS-003). The
   same file runs on M0 and on M3. $FE4 holds the address of the table, $FE8
   its length, and $FE0 gets `NAME` at the end. */
#define MARKER 0x4E414D45
#include "../exec/common.h"

static long make(const char *name, int attributes)
{
    long h = CALL(0x3C, LONG(name), attributes);

    return h < 0 ? h : CALL(0x3E, h);
}

static void gone(const char *name)
{
    CALL(0x43, LONG(name), 0x20);
    CALL(0x41, LONG(name));
}

int main(void)
{
    static char name[8];
    static const char *const odd[] = {"A ", " A", "A .B", "A. B", "A.B ", "A.", "A..", ".A", "A.B.", "A-", "-", "A.-B", "A B", "\xB1.TXT", "12345678.A", "#$%&()@^_`{}~"};
    int c, i;
    long h;

    CALL(0x0E, 2);
    note(CALL(0x39, LONG("\\XNRN")));
    note(CALL(0x3B, LONG("\\XNRN")));

    /* Each byte inside a name and before one. */
    for (c = 1; c < 256; c++) {
        /* Unicode has no character for these, or no file name with them. */
        if (c == 0x7F || c == 0x80 || c == 0xA0 || c >= 0xFD) {
            continue;
        }
        if (c == '/' || c == ':' || c == '\\' || (c >= 0x81 && c < 0xA0) || (c >= 0xE0 && c < 0xFD)) {
            continue;
        }
        name[0] = 'A';
        name[1] = c;
        name[2] = 'B';
        name[3] = 0;
        note(c);
        note(h = make(name, 0x20));
        if (h >= 0) {
            gone(name);
        }
        note(h = make(name + 1, 0x20));
        if (h >= 0) {
            gone(name + 1);
        }
    }
    for (i = 0; i < 16; i++) {
        int count = 0;

        note(make(odd[i], 0x20));
        for (h = CALL(0x4E, LONG(mailbox), LONG("*.*"), 0x20); h >= 0; h = CALL(0x4F, LONG(mailbox))) {
            count++;
            for (c = 0; c < 23 && ((char *)mailbox)[30 + c]; c++) {
                note(((unsigned char *)mailbox)[30 + c]);
            }
        }
        note(count);
        gone(odd[i]);
    }

    /* The ways to open, with the sharing in the high bits. $100 to $102 open
       dictionaries, which XNR does not. */
    make("F", 0x20);
    for (i = 0; i < 0x100; i++) {
        h = CALL(0x3D, LONG("F"), i);
        note(h);
        if (h >= 0) {
            CALL(0x3E, h);
        }
    }

    /* Each set of attributes against each change. */
    for (i = 0; i < 0x40; i++) {
        if (i & 0x18) {
            continue;
        }
        make("P", 0x20);
        note(0x10000 + i);
        note(CALL(0x43, LONG("P"), i));
        note(CALL(0x43, LONG("P"), 0xFFFF));
        note(h = CALL(0x3D, LONG("P"), 1));
        CALL(0x3E, h >= 0 ? h : 30);
        note(h = CALL(0x3C, LONG("P"), 0x20));
        CALL(0x3E, h >= 0 ? h : 30);
        CALL(0x43, LONG("P"), i);
        note(CALL(0x56, LONG("P"), LONG("Q")));
        note(CALL(0x43, LONG("Q"), 0xFFFF));
        CALL(0x56, LONG("Q"), LONG("P"));
        note(CALL(0x41, LONG("P")));
        gone("P");
        gone("Q");
        note(h = CALL(0x3C, LONG("P"), i));
        CALL(0x3E, h >= 0 ? h : 30);
        note(CALL(0x43, LONG("P"), 0xFFFF));
        gone("P");
    }
    /* A write to a file with no archive bit. */
    make("P", 0x20);
    CALL(0x43, LONG("P"), 0);
    h = CALL(0x3D, LONG("P"), 1);
    CALL(0x40, h, LONG("x"), LONG(1L));
    CALL(0x3E, h);
    note(CALL(0x43, LONG("P"), 0xFFFF));
    gone("P");
    gone("F");
    CALL(0x3B, LONG("\\"));
    note(CALL(0x3A, LONG("XNRN")));
    finish();
}
