/* The line editing of DOS (W6.4): what each control character and each
   character after ESC does to a line of _GETS, whose buffer still has the line
   before, and of _READ and _FGETS. PART 1 is one key after two characters, 2
   more keys together, 3 the calls that read a handle, 4 lines that are full. The
   guest puts the keys in the buffer itself; in part 4 the host presses `q` and
   RETURN too, each time the number at $FEC grows. HISTORY.X must not be
   resident: it edits lines itself. $FE0 gets EDTn. */
#define MARKER (0x45445430 + PART)
#define TABLE 6000
#include "../exec/common.h"

#define W16(address) (*(volatile unsigned short *)(address))
#define COUNT 0x812
#define NEWEST 0x814
#define BUFFER 0x81C

#define NO_CELLS 0x100

static unsigned char line[260];

static long iocs(long number, long value)
{
    register long d0 asm("d0") = number;
    register long d1 asm("d1") = value;

    asm volatile("trap #15" : "+d"(d0), "+d"(d1) : : "d2", "a0", "a1", "a2", "cc", "memory");
    return d0;
}

static void keys(const char *text)
{
    while (*text) {
        unsigned long at = W32(NEWEST) + 2;

        if (at >= BUFFER + 128) {
            at = BUFFER;
        }
        W16(at) = (unsigned char)*text++;
        W32(NEWEST) = at;
        W16(COUNT) = W16(COUNT) + 1;
    }
}

#define E "\x1b"
#define A "\x82\xa0" /* two bytes */
#define I "\x82\xa2"
#if PART == 2
static const struct {
    const char *before, *typed;
    int size;
} more[] = {
    /* 0 one of the line before, all of it, and past its end */
    {"abcdefg", E "S" E "S\r", 20}, {"abcdefg", E "U\r", 20}, {"abc", E "U" E "S" E "U\r", 20}, {"", E "S" E "U\r", 20},
    {"abcdefg", "XYZ" E "U\r", 20}, {"abc", "VWXYZ" E "U\r", 20},
    /* 6 up to a character, past one, and one that is not there */
    {"abcabc", E "Tb" E "Tb" E "Tb" "\r", 20}, {"abcabc", E "Tz" "Q\r", 20}, {"abcabc", E "Ta" "Q\r", 20},
    {"abcabc", E "Vc" E "U\r", 20}, {"abcabc", E "Vz" E "U\r", 20}, {"abcabc", E "Va" E "U\r", 20},
    {"abcabc", E "T\r" "Q\r", 20}, {"abcabc", E "V" E "S\r\r", 20}, {"abcabc", "X" E "Vc" "Y" E "U\r", 20},
    /* 15 back */
    {"abcdefg", E "S" E "S" E "S\x08" E "U\r", 20}, {"abcdefg", "XYZ\x08\x08" E "U\r", 20}, {"abcdefg", "\x08\x08" E "S\r", 20},
    {"abcdefg", E "Vd\x08" E "U\r", 20}, {"abcdefg", E "U" "12\x08\x08\x08" E "U\r", 20},
    /* 20 insert */
    {"abcdefg", E "S" E "P" "XY" E "U\r", 20}, {"abcdefg", E "P" "XY" E "P" "Z" E "U\r", 20},
    {"abcdefg", E "P" "XY\x08" E "U\r", 20}, {"abcdefg", E "P" "XY\x08\x08\x08" E "U\r", 20},
    {"abcdefg", E "P" "XY" E "S" "Z" E "U\r", 20}, {"abcdefg", E "P" "X" E "Td" "Z" E "U\r", 20},
    {"abcdefg", E "P" "X" E "Vd" "Z" E "U\r", 20}, {"abcdefg", E "P" "X" E "E" "Z" E "U\r", 20},
    {"abcdefg", E "P" "X" E "W" "Z" E "U\r", 20}, {"abcdefg", E "P" "X\x08" "Z" E "U\r", 20},
    /* 30 a new line before, all away, and a line further */
    {"abcdefg", "XYZ" E "W" E "U\r", 20}, {"abcdefg", "XYZ" E "W" "1" E "U" E "W" E "U\r", 20}, {"abcdefg", E "W" E "U\r", 20},
    {"abcdefg", "XYZ" E "E" E "U\r", 20}, {"abcdefg", "XYZ" E "J" E "U\r", 20}, {"abcdefg", E "Vd" E "E" E "U\r", 20},
    {"abcdefg", "XYZ" E "F" "a" E "U\r", 20}, {"abcdefg", "XYZ" E "F" "Q" "R\r", 20}, {"abcdefg", E "F" "a\r", 20},
    {"abcdefg", E "F" E "U\r\r", 20}, {"abcdefg", "ab" E "F" "\r" "R\r", 20}, {"abcdefg", "a\x01" "b" E "W" E "U\r", 20},
    /* 42 no room */
    {"abcdefg", E "U\r", 5}, {"abcdefg", E "U\r", 0}, {"abcdefg", "123" E "J" "456\r", 5}, {"abcdefg", E "Tg" "\r", 5},
    {"abcdefg", "12345" E "S\r", 5}, {"abcdefg", "12345\x08" "6\r", 5}, {"abcdefg", E "Tg" "\x08\x08" E "U\r", 5},
    {"abcdefg", "12345" E "V" E "W" "6" E "U\r", 5}, {"abcdefg", "12345" E "Tg\r", 5}, {"abcdefghij", E "Td" "\r", 2},
    /* two bytes */
    {A I "z", E "S" E "S" E "S\r", 20}, {A I "z", E "T" I "Q" E "U\r", 20}, {A I "z", E "V" I "Q" E "U\r", 20},
    {A I "z", "X" E "U\r", 20}, {"abcdefg", A E "U\r", 20}, {A I "z", E "S\x08" E "U\r", 20}, {A I "z", A "\x08" E "U\r", 20},
    {"abcdefg", A "\x08" E "U\r", 20}, {A I "z", "X\x08" E "U\r", 20}, {A I "z", "XY\x08" E "U\r", 20},
    {A I "z", E "P" "X" E "U\r", 20}, {A I "z", E "S" E "P" A "\x08" E "U\r", 20}, {A I "z", E "U\r", 3}, {A I "z", E "S" E "S\r", 3},
    {A I "z", E "T\xa2" E "U\r", 20}, {A I "z", E "Tz" "\r", 20}, {"\xb1\xb2\xb3", E "S\xc1" E "U\r", 20},
    {A I "z", "XYZ" E "U\r", 20}, {"a" A "b", "XY" E "U\r", 20}, {"a" A "b", E "S" E "S\x08\x08" E "U\r", 20},
    /* control characters in the line before */
    {"a\x01" "b\x7f" "c", E "U\x08\x08\x08\x08\r", 20}, {"a\x01" "b", E "S" E "S\x08" "\r", 20}, {"a\tb\x1b" "c", E "U\r", 20},
    {"abc", "\x7f\x80\xff\xfd\r", 20 + NO_CELLS}, {"abc", "\n\n" "a\n\r", 20}, {"abc", E E "S\r", 20}, {"abc", E "\x08" "q\r", 20},
    {"abc", E "\r" "q\r", 20}, {"abc", E A "q\r", 20 + NO_CELLS}, {"abc", E "\x80" "q\r", 20}, {"abc", E "\xa1" "q\r", 20}, {"abc", E "\xfd" "q\r", 20},
    {"abc", E "T" A "q\r", 20}, {"abc", E "T\xb1" "q\r", 20}, {"abc", "x" E "\xe5" "q\r\r", 20},
    /* over a stretch, and what puts the inserting out */
    {"abcabcabc", E "Wb" E "S\r", 20}, {"abcabcabc", E "Wa" E "U\r", 20}, {"abcabcabc", E "Wb" E "Wb" E "Wb" E "Wb" E "U\r", 20},
    {"abcabcabc", E "P" "X" E "Wb" "Y" E "U\r", 20}, {"abcabcabc", E "P" "X" E "Wz" "Y" E "U\r", 20}, {"abcabcabc", E "P" "X" E "Tz" "Y" E "U\r", 20},
    {"abcabcabc", E "P" "X" E "U" "Y\r", 20}, {"abcabcabc", E "P" "X" E "1" "Y" E "U\r", 20}, {"abcabcabc", E "P" "X" E "A" "Y" E "U\r", 20},
    {"abcabcabc", E "P" "X\n" "Y" E "U\r", 20}, {"abcabcabc", E "P" E "J" "Y" E "U\r", 20}, {"abcabcabc", "XY" E "P" E "J" "Z" E "U\r", 20},
    {"abcabcabc", "XY" E "P" E "F" " " "Z" E "U\r", 20}, {A I A "z", E "W" A E "U\r", 20}, {A I A "z", E "V" E "V" E "U\r", 20},
    {A I A "z", E "S" E "T" A E "V" E "U\r", 20}, {"abcdef", E "U" E "E" E "S\r", 20}, {A I "z", "X" E "E" E "U\r", 20},
    {A I "z", "X" E "J" "abc" E "U\r", 20}, {"abcdef", E "V" E "V" E "V" E "V" E "V" E "V" E "V" E "U" "x\x08" E "U\r", 20},
    {"abcdef", E "V\x08" E "U\r", 20}, {"abcdef", "a" E "V\x08" E "U\r", 20}, {"abc", E "P" A E "U\r", 20}, {A "b", E "V" "x\x08\x08" E "U\r", 20},
    {A I, E "T" I E "S" E "S\r", 20}, {A I, E "S" "x\x08\x08" E "U\r", 20}, {"a" A, "xy\x08\x08" E "U\r", 20}, {"abc", "\x80\x40" "d\x08\r", 20},
    {"abc", "\xf0\x40" "d\x08\x08" "z\r", 20}, {"abc", "\x01\x7f\x08\x08" "q\r", 20}, {"abc", "\x82\x0d" "z\r", 20}, {"abc", "\x82\x08" "z\r", 20 + NO_CELLS},
    {"abc", "\x82\x1b" "Sz\r", 20}, {"abcdefg", "12\x82\x83\r", 5}, {"abcdefg", "123" A "\r", 5}, {"abcdefg", "1234" E A "\r", 5 + NO_CELLS},
    {"aBcb", E "Tb" "\r", 20}, {"abcdefg", "XYZ" E "J" "R\r", 20}, {A I "z", E "V\x08" E "U\r", 20}, {A I "z", E "S" E "A" E "U\r", 20},
    /* the character after ESC F, as after ESC T */
    {"abcdefg", "XYZ" E "FZ" "1\r", 20}, {"abc", "a1c" E "Fc" "\r", 20}, {"abc", "xyz" E "Fa" "\r", 20}, {"abcdefg", "abcd" E "Fc" E "U\r", 20},
    {"abc", "p" A "q" E "F" A "z\r", 20}, {"abc", "xyz" E "P" E "Fz" "1" E "U\r", 20}, {"abc", "xyxy" E "Fx" E "Fy" "\r", 20},
};
#endif

#if PART == 3
/* 0 is _READ, 1 is _FGETS, 2 is _GETS. */
static const struct {
    const char *typed;
    int how;
    long count;
} lines[] = {
    {"abcdef\r", 0, 20}, {E "S" "X" E "U\r", 0, 20}, {E "Td" E "V" E "U\r", 0, 4}, {"", 0, 20}, {E "U\r", 0, 20},
    {"ab\x1a" "c\r", 0, 20}, {"\x1a\r", 0, 20}, {"ab" E "Zc\r", 0, 20}, {"\tq\x01\x15\r", 0, 20}, {"x" E "J" E "U\r", 0, 20},
    {"q" E "F" " " "z" E "U\r", 0, 20}, {"abcdef\r", 1, 20}, {E "S" E "U\r", 1, 20}, {E "U\x1a" "x\r", 1, 20},
    {"abc\x08" "d" E "U\r", 1, 20}, {A "x\x08\x08" "y\r", 1, 20}, {A I "\x08\r", 0, 20}, {E "S\r", 0, 20}, {"\r", 0, 20}, {E "U\r", 0, 20},
    {E "U\r", 2, 20}, {E "U\r", 0, 20}, {"abc\r", 0, 20}, {E "U" E "U\r", 2, 20}, {E "U\x1a" "x\r", 2, 20}, {E "U\r", 0, 20}, {"abcd\x1a" "ef\r", 0, 4}, {"", 0, 20},
    {E "U\r", 0, 20},
};
#endif

/* Which of the first 16 cells of the first two lines have something in them
   (the shapes of the letters are not those of M3), and the cursor. NO_CELLS is
   for codes without a shape, which look otherwise. */
static void screen(int look)
{
    const unsigned char *at = (const unsigned char *)0xE00000;
    unsigned long cells = 0;
    int i, y;

    for (i = 0; i < 32; i++) {
        unsigned char any = 0;

        for (y = 0; y < 16; y++) {
            unsigned long place = (i / 16 * 16 + y) * 128 + i % 16;

            any |= at[place] | at[place + 0x20000];
        }
        cells = cells << 1 | (any != 0);
    }
    note(look ? cells : 0);
    note(iocs(0x23, -1));
}

/* The buffer. What is behind the end of the line is no answer. */
static void rest(int from)
{
    int i;

    for (i = from; i < 28; i++) {
        line[i] = 0;
    }
    for (i = 0; i < 28; i += 4) {
        note(*(long *)(line + i));
    }
}

static void begin(int step)
{
    while (iocs(1, 0)) {
        iocs(0, 0);
    }
#ifdef SHOW
    CALL(0x02, '\r');
    CALL(0x02, '\n');
#else
    CALL(0x02, 0x1A);
#endif
    note(0x53540000 + step);
}

static void gets_(int step, const char *before, const char *typed, int size)
{
    int i;

    begin(step);
    for (i = 0; i < 28; i++) {
        line[i] = 0xAA;
    }
    line[0] = size;
    for (i = 0; before[i]; i++) {
        line[2 + i] = before[i];
    }
    line[1] = i;
    line[2 + i] = 0;
    keys(typed);
#if PART == 4
    W32(0xFEC) = 4 * step + 4; /* the host presses what the file says up to here */
#endif
    note(CALL(0x0A, LONG(line)));
    rest(line[1] + 3);
    screen(size < NO_CELLS);
    note(W16(COUNT));
}

static void read_(int step, const char *typed, int how, long count)
{
    int i;

    begin(step);
    for (i = 0; i < 28; i++) {
        line[i] = i > 1 && i < 7 ? "wxyz"[i - 2] : 0xAA;
    }
    keys(typed);
    line[0] = count;
    line[1] = 2; /* and 4 characters */
    count = (how == 2 ? CALL(0x0A, LONG(line)) : how ? CALL(0x1C, LONG(line), 0) : CALL(0x3F, 0, LONG(line), LONG(count)));
    note(count);
    rest(how ? count + 3 : count);
    screen(1);
    note(W16(COUNT));
}

int main(void)
{
    int i;
    long s = CALL(0x20, LONG(0));

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    iocs(0x1F, 0);
#if PART == 1
    for (i = 1; i < 32; i++) {
        static char typed[] = "XY?Z\r\r";

        /* CTRL+C ends the program, and P and N are about a printer. */
        if (i != 3 && i != 13 && i != 14 && i != 16 && i != 27) {
            typed[2] = i;
            gets_(i, "abcdefg", typed, 20);
        }
    }
    for (i = 32; i < 128; i++) {
        static char typed[] = "XY\x1b?dZ\r\r";

        typed[3] = i;
        gets_(i, "abcdefg", typed, 20);
    }
#elif PART == 2
#ifndef FIRST
#define FIRST 0
#endif
    for (i = FIRST; i < sizeof more / sizeof *more; i++) {
#ifdef SHOW
        if (i == FIRST + 28) {
            break;
        }
#endif
        gets_(i, more[i].before, more[i].typed, more[i].size);
    }
#elif PART == 4
    /* A full line forgets the keys that wait: the RETURN comes from the
       keyboard, after `q`. */
    for (i = 0; i < 11; i++) {
        static const char *const typed[] = {"123456789\r", "12" E "U" "3\r", "12345" E "A" "x\r", "1234" A "5\r", "12345" E "W" "6\r", E "Tg" "12\r",
                                            "123\x82\x83\r", "12" A A "\r", E "U" E "\x01" "\r", "ab\r", "1234\xe0\x40" "5\r"};

        gets_(i, "abcdefg", typed[i], i == 6 || i == 10 ? 5 + NO_CELLS : i == 9 ? 0 : 5);
    }
#else
    for (i = 0; i < sizeof lines / sizeof *lines; i++) {
        read_(i, lines[i].typed, lines[i].how, lines[i].count);
    }
#endif
    iocs(0x1E, 0);
    CALL(0x20, LONG(s));
    finish();
    return 0;
}
