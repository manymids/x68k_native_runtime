/* Drives, names taken apart, and the environment (T-DOS-003). The same file
   runs on M0, with a blank disk in drive B, and on M3 with two folders. $FE4
   holds the address of the table, $FE8 its length, and $FE0 gets `MISC`. */
#define MARKER 0x4D495343
#define TABLE 8000
#include "../exec/common.h"

static unsigned char got[256], text_of[700];

static void mark(int step)
{
    note(0x53540000 + step);
}

/* A call that fills a buffer: D0, and the buffer with $AA where untouched.
   What a call that fails left in it, and what is behind the end of the
   folder, is no answer, and is not kept. */
static void fills(int call_number, const char *name, int size)
{
    long r;
    int i;

    for (i = 0; i < 256; i++) {
        got[i] = 0xAA;
    }
    note(r = CALL(call_number, LONG(name), LONG(got)));
    for (i = 2; i < 67 && got[i]; i++) {
    }
    for (i = r < 0 ? 0 : i; i < (r < 0 ? 256 : 67); i++) {
        got[i] = 0;
    }
    for (i = 0; i < size; i += 4) {
        note(*(long *)(got + i));
    }
}

static void place(void)
{
    got[0] = 0;
    note(CALL(0x47, 0, LONG(got)));
    note(*(long *)got);
}

int main(void)
{
    static const char *const text[] = {
        "A.TXT", "a.txt", "A", "A.", "*.*", "?", "A*.T?T", "\\", "\\S1", "\\S1\\", "\\S1\\B.X", "D1\\X", "D1\\", ".", "..",
        "..\\X", "B:X.Y", "B:", "B:\\", "b:\\q\\z.abc", "A:\\XNRM\\..\\Q", "", " A.TXT", "A.TXT ", "NONE\\X", "1234567890123456",
        "12345678901234567890.X", "A.TXTX", "Z:X", "CON", "A+B", "A B", "\\A\\B\\C\\D.E", "\x8a\xbf\x8e\x9a.TXT", "/S1/X", "A.B.C",
        "12345678.ABC", "123456789.ABC", "*", "*.X", "X.*", "A:", "C:X", "PRN", "\\CON",
        /* Second bytes that are a `\\`, and devices with an extension. */
        "\x95\x5c\x8e\xa6", "\x83\x5c\x83\x74\x83\x67", "\\\x95\x5c\x8e\xa6\\\x94\x5c\x97\xcd", "\x95\x5c*", "\x95\x5c", "A.\x83\x5c",
        "\x83\x5c""CON", "\x83\x5c\\\x83\x5c.X", "B:\x95\x5c\\\x95\x5c", "CON.TXT", "nul.x", "AUX1", "\tX", "CON "};
    static unsigned char env[64] = {0, 0, 0, 64, 'A', '=', '1', 0, 'p', 'a', 't', 'h', '=', 'x', ';', 'y', 0, 'E', '=', 0, 'B', 'C', '=', 'q', 0, 0};
    static const char *const keys[] = {"A", "path", "PATH", "E", "B", "BC", "", "A=", "NONE"};
    int i;

    /* Drives. */
    mark(1);
    note(dos(0x19, 0, 0));
    for (i = 0; i < 6; i++) {
        static const int far[] = {25, 26, 27, 255, 0x101, 0xFFFF};

        note(CALL(0x0E, far[i]));
        note(dos(0x19, 0, 0));
        note(CALL(0x0E, i));
        note(dos(0x19, 0, 0));
    }
    CALL(0x0E, 0);
    CALL(0x39, LONG("\\XNRM"));
    CALL(0x3B, LONG("\\XNRM"));
    CALL(0x39, LONG("D1"));
    note(CALL(0x39, LONG("B:\\BB")));
    note(CALL(0x3B, LONG("B:\\BB")));
    place();
    for (i = 0; i < 4; i++) {
        got[0] = 0;
        note(CALL(0x47, i, LONG(got)));
        note(*(long *)got);
    }
    put("B:F", "in b", 4);
    note(CALL(0x43, LONG("B:\\BB\\F"), 0xFFFF));
    note(CALL(0x43, LONG("F"), 0xFFFF));
    note(CALL(0x0E, 1));
    place();
    note(CALL(0x43, LONG("F"), 0xFFFF));
    note(CALL(0x43, LONG("A:D1"), 0xFFFF));
    note(CALL(0x56, LONG("F"), LONG("A:F")));
    note(CALL(0x56, LONG("F"), LONG("A:\\XNRM\\F")));
    note(CALL(0x56, LONG("A:D1"), LONG("B:D1")));
    note(CALL(0x3B, LONG("A:\\")));
    place();
    note(CALL(0x0E, 0));
    place();
    note(CALL(0x3B, LONG("\\XNRM")));
    for (i = 0; i < 4; i++) {
        note(CALL(0x0F, i));                      /* _DRVCTRL, the state */
    }

    mark(2);
    for (i = 0; i < (int)(sizeof text / sizeof text[0]); i++) {
        note(0x10000 + i);
        fills(0x29, text[i], 88);                 /* _NAMESTS */
    }
    mark(3);
    for (i = 0; i < (int)(sizeof text / sizeof text[0]); i++) {
        note(0x10000 + i);
        fills(0x37, text[i], 92);                 /* _NAMECK */
    }

    mark(4);
    for (i = 0; i < 9; i++) {
        int k;

        for (k = 0; k < 256; k++) {
            got[k] = 0xAA;
        }
        note(CALL(0x53, LONG(keys[i]), LONG(env), LONG(got)));
        note(*(long *)got);
        note(((long *)got)[1]);
    }

    /* A value of 600 bytes, the last of a name, and sizes that are too small,
       which nobody asks. */
    for (i = 0; i < 4; i++) {
        static unsigned char large[700];
        static const int sizes[] = {700, 12, 4, 0};
        int k;

        for (k = 0; k < 600; k++) {
            large[k + 6] = 'a' + k % 26;
        }
        large[4] = 'V';
        large[5] = '=';
        large[607] = 'Z';
        large[608] = '=';
        large[609] = 'e';
        *(long *)large = sizes[i];
        for (k = 0; k < 700; k++) {
            text_of[k] = 0xAA;
        }
        note(CALL(0x53, LONG("V"), LONG(large), LONG(text_of)));
        note(*(long *)(text_of + 252));
        note(*(long *)(text_of + 596));
        note(*(long *)(text_of + 600));
        note(CALL(0x53, LONG("Z"), LONG(large), LONG(text_of)));
        note(*(long *)text_of);
    }

    /* What the console says of itself, and what a file on B is. */
    mark(5);
    note(CALL(0x23, 14, 0xFFFF));
    note(CALL(0x23, 16, 0xFFFF));
    i = CALL(0x3D, LONG("B:\\BB\\F"), 0);
    note(CALL(0x44, 0, i));
    CALL(0x3E, i);

    /* A read-only folder. */
    mark(6);
    note(CALL(0x39, LONG("RO")));
    note(CALL(0x43, LONG("RO"), 0x13));
    note(CALL(0x43, LONG("RO"), 0xFFFF));
    note(CALL(0x39, LONG("RO\\IN")));
    put("RO\\F", "f", 1);
    note(CALL(0x43, LONG("RO\\F"), 0xFFFF));
    note(CALL(0x41, LONG("RO\\F")));
    note(CALL(0x3A, LONG("RO")));
    note(CALL(0x3A, LONG("RO\\IN")));
    note(CALL(0x56, LONG("RO"), LONG("RP")));
    note(CALL(0x43, LONG("RP"), 0xFFFF));
    note(CALL(0x43, LONG("RO"), 0xFFFF));
    note(CALL(0x3A, LONG("RP")));
    note(CALL(0x43, LONG("RP"), 0x10));
    note(CALL(0x43, LONG("RO"), 0x10));
    note(CALL(0x3A, LONG("RP")));
    note(CALL(0x3A, LONG("RO")));
    note(CALL(0x39, LONG("RP")));
    note(CALL(0x43, LONG("RP"), 0xFFFF));
    note(CALL(0x3A, LONG("RP")));

    /* M0 writes the byte as it is, so that a folder can become a file; those
       values are left out, and so is that of the volume name. */
    for (i = 0; i < 0x40; i++) {
        if (i & 0x18) {
            continue;
        }
        CALL(0x39, LONG("RO"));
        put("RF", "f", 1);
        note(CALL(0x43, LONG("RO"), i | 0x10));
        note(CALL(0x43, LONG("RO"), 0xFFFF));
        note(CALL(0x3B, LONG("RO")));
        CALL(0x3B, LONG("\\XNRM"));
        note(CALL(0x3A, LONG("RO")));
        CALL(0x43, LONG("RO"), 0x10);
        CALL(0x3A, LONG("RO"));
        note(CALL(0x43, LONG("RF"), i));
        note(CALL(0x43, LONG("RF"), 0xFFFF));
        CALL(0x43, LONG("RF"), 0x20);
        CALL(0x41, LONG("RF"));
    }

    /* Programs on B. */
    mark(7);
    put("B:\\CH.X", child_x, child_end - child_x);
    exec(0, "B:\\CH.X", "", 0);
    note(regs[0]);
    for (i = 0; i < 3; i++) {
        static const char *const lines[] = {"b:\\ch a b", "B:CH", "CH x"};
        static unsigned char path[32] = {0, 0, 0, 32, 'p', 'a', 't', 'h', '=', 'C', ':', '\\', ';', 'B', ':', '\\', 0, 0};
        static unsigned char line[256];
        int k;

        for (k = 0; k < 256; k++) {
            got[k] = line[k] = 0;
        }
        for (k = 0; lines[i][k]; k++) {
            got[k] = lines[i][k];
        }
        exec(2, (char *)got, line, path);
        note(regs[0]);
        for (k = 0; k < 20; k += 4) {
            note(*(long *)(got + k));
        }
        note(*(long *)line);
    }
    CALL(0x41, LONG("B:\\CH.X"));
    /* Found by `path` in a folder whose name ends with such a byte, by a name
       that has one, and with a size of the environment that is too small. */
    CALL(0x39, LONG("B:\\\x95\x5c"));
    put("B:\\\x95\x5c\\\x83\x5c.X", child_x, child_end - child_x);
    for (i = 0; i < 2; i++) {
        static unsigned char path[32] = {0, 0, 0, 32, 'p', 'a', 't', 'h', '=', 'B', ':', '\\', 0x95, 0x5C, 0, 0};
        static unsigned char line[256];
        int k;

        path[3] = i ? 8 : 32;
        for (k = 0; k < 256; k++) {
            got[k] = line[k] = 0;
        }
        got[0] = 0x83;
        got[1] = 0x5C;
        got[2] = ' ';
        got[3] = 'x';
        exec(2, (char *)got, line, path);
        note(regs[0]);
        for (k = 0; k < 20; k += 4) {
            note(*(long *)(got + k));
        }
        note(*(long *)line);
    }
    CALL(0x41, LONG("B:\\\x95\x5c\\\x83\x5c.X"));
    note(CALL(0x3A, LONG("B:\\\x95\x5c")));

    mark(8);
    note(dos(0x0D, 0, 0));                        /* _FFLUSH */
    CALL(0x3B, LONG("B:\\"));
    CALL(0x41, LONG("B:\\BB\\F"));
    note(CALL(0x3A, LONG("B:\\BB")));
    note(CALL(0x3A, LONG("D1")));
    CALL(0x41, LONG("F"));
    CALL(0x3B, LONG("\\"));
    note(CALL(0x3A, LONG("XNRM")));
    finish();
}
