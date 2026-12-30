/* What the keys give after _FNCKEY has defined them. The same file runs on M0
   without the Japanese input program, IOCS.X and HISTORY.X, and on M3. $FE4
   holds the address of the table, $FE8 its length, and $FE0 gets `FKEY`. */
#define MARKER 0x464B4559
#define TABLE 9000
#include "../exec/common.h"

static unsigned char keys[712];

static void iocs(int number, long d1)
{
    register long r0 __asm__("d0") = number;
    register long r1 __asm__("d1") = d1;

    __asm__ volatile("trap #15" : "+d"(r0), "+d"(r1) : : "d2", "a0", "a1", "a2", "cc", "memory");
}

static void key(int code)
{
    iocs(0x05, code);
}

static void tap(int code)
{
    key(code);
    key(code | 0x80);
}

static void line(void)
{
    long c;
    int i;

    tap(0x1D);
    for (i = 0; i < 40; i++) {
        c = CALL(0x08);
        note(c);
        if (c == 13) return;
    }
}

int main(void)
{
    static const unsigned char codes[] = {0x36, 0x37, 0x38, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x54, 0x5E};
    static const unsigned char shifts[] = {0, 0x70, 0x71, 0x72, 0x73};
    static const char *const forms[] = {"plain", "\xfe""1234567after", "\xfe""12\0""4567after", "\xfe", "\x82\xa0\xfez", "a\x02\x10\x0e\x1az", "\xfe""1234567", "", "123456789012345678901234567890", "\xfe""12345678\xfe""1234567z"};
    int i, j, k;

    for (i = 0; i < 20; i++) {
        keys[i * 32] = 'A' + i;
        keys[i * 32 + 1] = '.';
    }
    for (i = 0; i < 12; i++) {
        keys[640 + i * 6] = 'a' + i;
        keys[641 + i * 6] = '.';
    }
    CALL(0x21, 0x100, LONG(keys));
    for (k = 0; k < 5; k++) {
        note(0x53540000 + k);
        for (i = 0; i < 22; i++) {
            int code = i < 12 ? codes[i] : 0x63 + i - 12;

            iocs(0x03, 0);
            note(0x10000 + code);
            if (shifts[k]) key(shifts[k]);
            tap(code);
            line();
            if (shifts[k]) key(shifts[k] | 0x80);
            CALL(0x0C, 0);
        }
    }
    iocs(0x03, 0);
    note(0x53540010);
    for (i = 0; i < 10; i++) {
        for (j = 0; j < 32; j++) keys[j] = 0;
        for (j = 0; j < 31 && (forms[i][j] || forms[i][j + 1]); j++) keys[j] = forms[i][j];
        CALL(0x21, 0x101, LONG(keys));
        note(0x10000 + i);
        tap(0x63);
        line();
        /* With no 0 in its six bytes, M0 goes on in what the last key left. */
        for (j = 0; j < 5; j++) keys[640 + j] = keys[j];
        keys[645] = 0;
        CALL(0x21, 0x115, LONG(keys + 640));
        tap(0x38);
        line();
    }
    /* What is read piece by piece, defined again between, and forgotten. */
    note(0x53540020);
    CALL(0x21, 0x101, LONG("abcdef"));
    tap(0x63);
    note(CALL(0x0B));
    note(CALL(0x06, 0xFE));
    note(CALL(0x08));
    note(CALL(0x24, 1, 0));
    note(CALL(0x24, 0, 0));
    CALL(0x21, 0x101, LONG("UVWXYZ"));
    note(CALL(0x08));
    note(CALL(0x0B));
    note(CALL(0x0C, 0));
    note(CALL(0x0B));
    tap(0x63);
    note(CALL(0x24, 1, 0));
    CALL(0x21, 0x101, LONG("12345"));
    line();
    finish();
}
