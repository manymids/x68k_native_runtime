/* The console of DOS as the S2 programs use it: _CONCTRL, _FNCKEY, _KEYCTRL,
   and _SUPER, _BREAKCK, _INTVCS, _INTVCG, _IOCTRL, _BUS_ERR and _ALLCLOSE.
   The same file runs on M0 without the Japanese input program, IOCS.X and
   HISTORY.X, and on M3. $FE4 holds the address of the table, $FE8 its length,
   and $FE0 gets `CONS`. */
#define MARKER 0x434F4E53
#define TABLE 6000
#include "../exec/common.h"

static unsigned char keys[712], back[712];

static void mark(int step)
{
    note(0x53540000 + step);
}

static long iocs(int number, long d1, long d2)
{
    register long d0 __asm__("d0") = number;
    register long r1 __asm__("d1") = d1;
    register long r2 __asm__("d2") = d2;

    __asm__ volatile("trap #15" : "+d"(d0), "+d"(r1), "+d"(r2) : : "a0", "a1", "cc", "memory");
    return d0;
}

/* Planes 0 and 1 of text rows `from` to `to`, as one number. */
static unsigned long rows(int from, int to)
{
    unsigned long sum = 0;
    int plane, row, i;

    for (plane = 0; plane < 2; plane++) {
        for (row = from; row < to; row++) {
            unsigned long *at = (unsigned long *)(0xE00000 + plane * 0x20000L + row * 2048L);

            for (i = 0; i < 512; i++) {
                sum = (sum << 1 | sum >> 31) + *at++;
            }
        }
    }
    return sum;
}

/* The screen: its two parts, and where the console is. */
static void look(void)
{
    long ssp = CALL(0x20, 0, 0);

    note(rows(0, 31));
    note(rows(31, 32));
    CALL(0x20, LONG(ssp));
    note(W32(0x948));
    note(W32(0x970));
    note(W32(0x974));
}

static void letters(void)
{
    int row;

    CALL(0x23, 10, 2);
    for (row = 0; row < 24; row++) {
        CALL(0x23, 3, row, row);
        CALL(0x23, 1, LONG("The quick brown fox\x82\xa0\x82\xa2 0123456789 jumps over the lazy dog"));
    }
    CALL(0x23, 3, 20, 10);
}

static void fill_keys(int seed)
{
    static const char *const text[] = {
        "LIST\r", "\xfe""LABEL7X\x1bS", "", "\x82\xa0\x82\xa2\x82\xa4\x82\xa6", "a\x82\xa0\x82\xa2\x82\xa4", "\x1b\x01\x7f\r\n\t", "123456789012345678901234567890",
        "\xfe\x90\xe6\x93\xaa\x8d\x73 \x1bT", "\xfe""AB", "\xb1\xb2\xb3\xb4\xb5\xb6\xb7", "\xfe\xfe""1234567", "x\xfey", "ABCDEF\x82\xa0"};
    int i, j;

    for (i = 0; i < 712; i++) {
        keys[i] = 0;
    }
    for (i = 0; i < 20; i++) {
        const char *from = text[(i + seed) % 13];

        for (j = 0; from[j] && j < 31; j++) {
            keys[i * 32 + j] = from[j];
        }
    }
    for (i = 0; i < 12; i++) {
        keys[640 + i * 6] = '!' + i;
        keys[641 + i * 6] = i & 1 ? 'k' : 0;
    }
}

static void get_keys(int number, int bytes)
{
    int i;

    for (i = 0; i < 712; i++) {
        back[i] = 0xAA;
    }
    note(CALL(0x21, number, LONG(back)));
    for (i = 0; i < bytes; i += 4) {
        note(*(long *)(back + i));
    }
}

int main(void)
{
    static const unsigned short places[][2] = {{0, 0}, {95, 30}, {96, 0}, {0, 31}, {200, 50}, {5, 5}, {0xFFFF, 3}, {3, 0xFFFF}, {0xFFFF, 0xFFFF}, {40, 12}};
    static const unsigned short counts[] = {0, 1, 3, 40, 200};
    static const unsigned short regions[][2] = {{0, 30}, {0, 31}, {2, 10}, {5, 0}, {5, 1}, {30, 1}, {31, 1}, {20, 31}, {0, 32}, {0xFFFF, 0xFFFF}, {0, 0xFFFF}, {4, 20}};
    static const unsigned short vectors[] = {0xFFF1, 0xFFF2, 0xFFF0, 0x2D, 0x20, 0x90, 0xFF23, 0xFFFF, 0x1F0, 0x100};
    static long from = 0x12345678, to;
    long r, ssp;
    int i, j;

    /* _SUPER */
    mark(1);
    ssp = CALL(0x20, 0, 0);
    note(ssp > 0);
    note(CALL(0x20, 0, 0));
    note(W32(0xE00000) >= 0);
    CALL(0x20, LONG(ssp));
    note(ssp == CALL(0x20, 0, 0));
    CALL(0x20, LONG(ssp));

    /* The console as it is found, without its cursor. */
    mark(2);
    note(CALL(0x23, 14, 0xFFFF));
    note(CALL(0x23, 16, 0xFFFF));
    note(CALL(0x23, 18));
    fill_keys(0);
    note(CALL(0x21, 0x100, LONG(keys)));
    note(CALL(0x23, 14, 0));
    note(CALL(0x23, 10, 2));
    look();

    mark(3);
    for (i = 0; i < 10; i++) {
        note(CALL(0x23, 3, places[i][0], places[i][1]));
        note(W32(0x974));
    }
    note(CALL(0x23, 0, 'A'));
    note(CALL(0x23, 0, 0x82A0));
    note(CALL(0x23, 0, 0x1234));
    note(CALL(0x23, 0, '\n'));
    note(CALL(0x23, 0, '\r'));
    note(CALL(0x23, 1, LONG("\x1b[5;9HX\x1b[33mcolor\x1b[m \x83\x5c\r\n")));
    note(CALL(0x23, 1, LONG("")));
    look();

    mark(4);
    for (i = 0; i < 20; i++) {
        note(CALL(0x23, 2, i));
        note(CALL(0x23, 0, 'a' + i));
    }
    note(CALL(0x23, 2, 0xFFFF));
    note(CALL(0x23, 2, 3));
    look();

    mark(5);
    for (i = 4; i <= 9; i++) {
        for (j = 0; j < 5; j++) {
            letters();
            note(CALL(0x23, i, counts[j]));
            note(W32(0x974));
        }
        look();
    }
    mark(6);
    for (i = 10; i <= 13; i++) {
        for (j = 0; j < 6; j++) {
            letters();
            note(CALL(0x23, i, j));
            look();
        }
    }
    letters();
    note(CALL(0x23, 12, 100));
    look();
    letters();
    note(CALL(0x23, 13, 100));
    look();

    /* The row of the function keys, and the lines the console has. */
    mark(7);
    for (i = 0; i < 6; i++) {
        letters();
        note(CALL(0x23, 14, i));
        look();
        note(CALL(0x23, 14, 0xFFFF));
    }
    for (i = 0; i < 4; i++) {
        for (j = 0; j < 4; j++) {
            CALL(0x23, 14, i);
            letters();
            note(CALL(0x23, 14, j));
            look();
        }
    }
    for (i = 0; i < 13; i++) {
        fill_keys(i);
        note(CALL(0x21, 0x100, LONG(keys)));
        note(CALL(0x23, 14, i & 1));
        look();
    }
    /* A set of all keys, or of one, while they are shown. */
    CALL(0x23, 14, 0);
    fill_keys(3);
    note(CALL(0x21, 0x100, LONG(keys)));
    look();
    note(CALL(0x21, 0x101, LONG("one")));
    look();
    note(CALL(0x21, 0x10B, LONG("eleven")));
    look();
    note(CALL(0x23, 14, 1));
    look();

    mark(8);
    get_keys(0, 712);
    for (i = 1; i <= 34; i++) {
        note(0x10000 + i);
        get_keys(i, 36);
    }
    for (i = 0; i < 6; i++) {
        static const unsigned short numbers[] = {0x101, 0x114, 0x115, 0x120, 0x121, 0x202};

        note(CALL(0x21, numbers[i], LONG("0123456789012345678901234567890123456789")));
    }
    get_keys(0, 712);

    mark(9);
    for (j = 0; j < 3; j++) {
        CALL(0x23, 14, j == 0 ? 0 : 3);
        for (i = 0; i < 12; i++) {
            letters();
            note(CALL(0x23, 15, regions[i][0], regions[i][1]));
            look();
            CALL(0x23, 3, 0, 40);
            note(CALL(0x23, 1, LONG("one\r\ntwo\r\nthree\r\n")));
            look();
            if (j == 2) {
                note(CALL(0x23, 14, i & 3));
                look();
                CALL(0x23, 14, 3);
            }
        }
    }
    CALL(0x23, 14, 0);
    /* A sum that goes round in 16 bits. */
    for (i = 0; i < 10; i++) {
        static const unsigned short round[][2] = {
            {0xFFFF, 5}, {0, 0xFFFF}, {3, 0xFFFF}, {0xFFFF, 0xFFFF}, {0xFFFE, 3},
            {0x8000, 0x8001}, {0x1234, 0xEDCD}, {0xFFE0, 0x3F}, {0xFFE0, 0x40}, {0x9FFF, 0x6001}};

        note(CALL(0x23, 15, round[i][0], round[i][1]));
        note(W32(0x970));
        note(W32(0x948));
        CALL(0x23, 15, 0, 31);
    }

    mark(10);
    for (i = 0; i < 9; i++) {
        note(CALL(0x23, 16, i));
        note(CALL(0x23, 18));
        note(CALL(0x23, 16, 0xFFFF));
        note(CALL(0x23, 14, 0xFFFF));
        note(W32(0x93C) >> 16);
        letters();
        look();
    }
    for (i = 0; i < 4; i++) {
        note(CALL(0x23, 14, i));
        note(CALL(0x23, 16, i));
        note(CALL(0x23, 18));
        note(CALL(0x23, 14, 0xFFFF));
        look();
    }
    note(CALL(0x23, 16, 0));
    note(CALL(0x23, 14, 0));
    note(CALL(0x23, 17));
    note(CALL(0x23, 18));
    for (i = 19; i < 24; i++) {
        note(CALL(0x23, i, 0, 0));
    }
    note(CALL(0x23, 0xFFFF, 0, 0));

    mark(11);
    CALL(0x0C, 0);
    note(CALL(0x24, 1, 0));
    iocs(0x05, 0x1E, 0);
    note(CALL(0x24, 1, 0));
    note(CALL(0x24, 1, 1));
    note(CALL(0x24, 0, 0));
    note(CALL(0x24, 1, 0));
    note(CALL(0x24, 2, 0));
    for (i = 0; i < 16; i++) {
        note(CALL(0x24, 3, i));
    }
    for (i = 0; i < 6; i++) {
        static const unsigned short insert[] = {0xFFFF, 0xFF, 0xFFFF, 0, 1, 0xFFFF};

        note(CALL(0x24, 4, insert[i]));
        note(CALL(0x24, 4, 0xFFFF));
    }
    CALL(0x24, 4, 0);
    note(CALL(0x24, 5, 0));
    note(CALL(0x24, 6, 0));
    note(CALL(0x24, 0xFFFF, 0));
    CALL(0x0C, 0);

    mark(12);
    for (i = 0; i < 9; i++) {
        static const unsigned short how[] = {0xFFFF, 0, 1, 2, 3, 0, 7, 0xFFFE, 0};

        note(CALL(0x33, how[i]));
        note(CALL(0x33, 0xFFFF));
    }

    /* Vectors: what is there differs, what is put there does not. */
    mark(13);
    for (i = 0; i < 10; i++) {
        r = CALL(0x35, vectors[i]);
        note(CALL(0x25, vectors[i], 0x12, 0x3456) == r);
        note(CALL(0x35, vectors[i]));
        note(CALL(0x25, vectors[i], LONG(r)));
        note(CALL(0x35, vectors[i]) == r);
        note(vectors[i] < 0x100 ? W32(vectors[i] * 4) == (unsigned long)r : -1);
    }

    mark(14);
    CALL(0x41, LONG("F"));
    put("F", "abcdef", 6);
    r = CALL(0x3D, LONG("F"), 2);
    note(r);
    for (i = 0; i < 7; i++) {
        note(CALL(0x44, 0, i));
    }
    note(CALL(0x44, 6, 0));
    note(CALL(0x44, 7, 0));
    note(CALL(0x44, 6, 1));
    note(CALL(0x44, 7, 1));
    note(CALL(0x44, 6, r));
    note(CALL(0x44, 7, r));
    note(CALL(0x44, 6, 20));
    note(CALL(0x44, 7, 20));
    note(CALL(0x44, 2, 0, LONG(back), 0, 4));
    note(CALL(0x44, 2, r, LONG(back), 0, 4));
    note(CALL(0x44, 2, 20, LONG(back), 0, 4));
    note(CALL(0x44, 3, r, LONG(back), 0, 4));
    CALL(0x3D, LONG("F"), 0);
    note(CALL(0x1F));
    for (i = 0; i < 8; i++) {
        note(CALL(0x44, 0, i));
    }
    note(CALL(0x3F, r, LONG(back), 0, 4));
    note(CALL(0x3D, LONG("F"), 0));
    note(CALL(0x1F));
    note(CALL(0x1F));
    note(CALL(0x41, LONG("F")));

    mark(15);
    for (i = 0; i < 6; i++) {
        static const unsigned short sizes[] = {1, 2, 4, 0, 3, 8};

        to = 0;
        note(CALL(0xF7, LONG(&from), LONG(&to), sizes[i]));
        note(to);
        note(CALL(0xF7, LONG((char *)&from + 1), LONG(&to), sizes[i]));
        note(CALL(0xF7, LONG(&from), LONG((char *)&to + 1), sizes[i]));
    }

    CALL(0x23, 17);
    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = (unsigned long)next - (unsigned long)table;
    W32(0xFE0) = MARKER;
    for (;;) {
    }
}
