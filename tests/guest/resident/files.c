/* _FILES and _NFILES with every kind of attribute, and with $100, which HISTORY
   adds to complete a name: a name without an extension then stands for all
   (S4). */
#define MARKER (0x46494C30 + PART) /* FIL1 */
#define TABLE 4000
#include "go.h"

static unsigned char b[60];

/* _FILES of one pattern, to the end. */
static void look(const char *pattern, int wanted)
{
    long found;
    int i;

    for (i = 0; i < 60; i++) {
        b[i] = 0;
    }
    found = CALL(0x4E, LONG(b), LONG(pattern), wanted);
    note(b[0]);
    for (i = 0; i < 12; i++) {
        note(found);
        if (found < 0) {
            break;
        }
        note(b[21]);
        note(*(long *)(b + 30));
        note(*(long *)(b + 34));
        for (found = 30; found < 53; found++) {
            b[found] = 0;
        }
        found = CALL(0x4F, LONG(b));
    }
}

#if PART == 2
/* `..` at the end of a pattern, from each depth of folders. */
int main(void)
{
    static const unsigned short wanted[] = {0x20, 0x30, 0x110, 0x120, 0x130, 0x100, 0x320};
    static const char *const from[] = {"\\", "SUB", "DEEP"};
    static const char *const patterns[] = {"..", ".", "..\\", "..\\..", ".\\..", "..\\.", "...", "..\\sub", "..\\sub\\..",
        "\\sub\\..", "\\sub\\deep\\..", "sub\\..", "none\\..", "..x", "..\\none", ".\\.\\..", "\\.."};
    int i, j, k;

    begin();
    CALL(0x0E, 1);
    put("A.B", "a", 1);
    CALL(0x39, LONG("SUB"));
    CALL(0x39, LONG("SUB\\DEEP"));
    put("SUB\\IN", "a", 1);
    put("SUB\\DEEP\\LAST.C", "a", 1);
    for (k = 0; k < 3; k++) {
        CALL(0x3B, LONG(from[k]));
        for (i = 0; i < sizeof patterns / sizeof *patterns; i++) {
            for (j = 0; j < sizeof wanted / sizeof *wanted; j++) {
                note(0xCC000000 | (long)k << 20 | i << 12 | wanted[j]);
                look(patterns[i], wanted[j]);
            }
        }
    }
    CALL(0x3B, LONG("\\"));
    finish();
}
#else
int main(void)
{
    static const unsigned short wanted[] = {0, 1, 2, 4, 8, 0x10, 0x20, 0x30, 0x37, 0xFF, 0x100, 0x110, 0x120, 0x130, 0x101,
        0x200, 0x220, 0x1020, 0x8020, 0xFF00, 0xFFFF, 0x40, 0x80, 0x300, 0x520, 0x920, 0x1120, 0x2120, 0x4120, 0x8120, 0xFF20, 0x1FF, 0x7F20, 0x320};
    static const char *const patterns[] = {"con*", "con*.", "con*.*", "con", "con.", "config", "conro", "con?", "con2",
        "*", "*.", ".*", ".s*", "?", "con*.?", "conf*.s", "sub\\*", "sub\\in", "sub\\", "sub", "abcdefghi", "nul", "con.*", "none\\*", "none\\", "", ".", "..", "sub\\.", "\\none*", "sub\\.*", "con:*", "q:*"};
    int i;

    begin();
    CALL(0x0E, 1);
    /* In the order of the names, in which a folder of the host gives them. */
    put("ABCDEFGHI.J", "a", 1);
    CALL(0x39, LONG("CON2"));
    put("CONFIG.SYS", "abc", 3);
    put("CONHID", "a", 1);
    CALL(0x43, LONG("CONHID"), 0x22);
    put("CONNONE", "a", 1);
    CALL(0x43, LONG("CONNONE"), 0);
    put("CONRO", "abcd", 4);
    CALL(0x43, LONG("CONRO"), 1);
    put("CONSYS.S", "a", 1);
    CALL(0x43, LONG("CONSYS.S"), 4);
    CALL(0x39, LONG("SUB"));
    put("SUB\\IN", "a", 1);
    put("SUB\\INNER.TXT", "a", 1);
    for (i = 0; i < sizeof wanted / sizeof *wanted; i++) {
        note(0xCC000000 | wanted[i]);
        look("con*", wanted[i]);
    }
    for (i = 0; i < sizeof patterns / sizeof *patterns; i++) {
        note(0xCC010000 | i);
        look(patterns[i], 0x30);
        note(0xCC020000 | i);
        look(patterns[i], 0x130);
    }
    finish();
}
#endif
