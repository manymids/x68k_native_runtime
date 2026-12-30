/* A program for the tests of `xnr invoke`. The first letter of its arguments
   says what it does. */
#include "../exec/common.h"

static unsigned char buffer[4096], screens[400000];

static long length(const char *text)
{
    long n;

    for (n = 0; text[n]; n++) {
    }
    return n;
}

static void say(const char *text)
{
    CALL(0x40, 1, LONG(text), LONG(length(text)));
}

static void number(long value)
{
    static char digits[12];
    int at = 11;
    unsigned long rest = value < 0 ? -value : value;

    do {
        digits[--at] = '0' + rest % 10;
        rest /= 10;
    } while (rest);
    if (value < 0) {
        digits[--at] = '-';
    }
    say(digits + at);
    say(" ");
}

static long make(const char *name)
{
    return CALL(0x3C, LONG(name), 0x20);
}

static void iocs(long number, long value, void *at)
{
    register long d0 asm("d0") = number;
    register long d1 asm("d1") = value;
    register void *a1 asm("a1") = at;

    asm volatile("trap #15" : "+d"(d0), "+d"(d1), "+a"(a1) : : "d2", "a0", "a2", "cc", "memory");
}

int main(void)
{
    static unsigned short block[8];
    long psp = dos(0x51, 0, 0) - 16;
    unsigned char *line = *(unsigned char **)(psp + 0x20);
    char *args = (char *)line + 1;
    long h, n;

    while (*args == ' ') {
        args++;
    }
    switch (*args) {
    case 'e': /* its line, the variable V, and an exit code */
        say(args);
        if (CALL(0x53, LONG("V"), LONG(0L), LONG(buffer)) >= 0) {
            say("|");
            say((char *)buffer);
        }
        CALL(0x40, 2, LONG("!"), LONG(1L));
        CALL(0x4C, 300);
    case 'i': /* what it is given, to the console */
        while ((n = CALL(0x3F, 0, LONG(buffer), LONG((long)sizeof buffer))) > 0) {
            CALL(0x40, 1, LONG(buffer), LONG(n));
        }
        CALL(0x4C, 0);
    case 'w': /* files on B, and what became of files elsewhere */
        number(CALL(0x39, LONG("B:\\OUT")));
        h = make("B:\\OUT\\\x95\x5c.TXT");
        CALL(0x40, h, LONG("made\r\n"), LONG(6L));
        CALL(0x43, LONG("B:\\OUT\\\x95\x5c.TXT"), 0x01);
        CALL(0x3E, h);
        CALL(0x3E, make("B:\\EMPTY"));
        number(make("A:\\NEW"));
        number(CALL(0x41, LONG("A:\\IN.TXT")));
        number(make("C:\\NEW"));
        number(make("D:\\NEW"));
        number(dos(0x19, 0, 0));
        CALL(0x4C, 0);
    case 'l': /* a file, a word, and no end */
        h = make("B:\\PART");
        CALL(0x40, h, LONG("part"), LONG(4L));
        CALL(0x3E, h);
        say("on");
        for (;;) {
        }
    case 'o': /* no end of output */
        for (;;) {
            CALL(0x40, 1, LONG(buffer), LONG((long)sizeof buffer));
        }
    case 's': /* one call that clears the screen for each byte */
    case 'S': /* and one that moves it */
        for (n = 0; n < (long)sizeof screens; n++) {
            screens[n] = *args == 's' ? 0x1A : '\n';
        }
        say("on");
        CALL(0x40, 1, LONG(screens), LONG((long)sizeof screens));
        CALL(0x4C, 0);
    case 'g': /* one call that draws a long text, each letter large */
        for (n = 0; n < (long)sizeof screens - 1; n++) {
            screens[n] = '#';
        }
        iocs(0x10, 12, 0);
        iocs(0x90, 0, 0);
        block[2] = (long)screens >> 16;
        block[3] = (long)screens;
        block[4] = 0x552A;
        block[5] = 7;
        block[6] = 0x0200;
        say("on");
        iocs(0xBD, 0, block);
        CALL(0x4C, 0);
    case 'z': /* many files, and no end */
        for (n = 0; n < 990; n++) {
            static char name[] = "B:\\\x8a\xbf\x8e\x9a\x8a\xbf\x8e\x9a\x8a\xbf\x8e\x9a" "000.TXT";

            name[15] = '0' + n / 100;
            name[16] = '0' + n / 10 % 10;
            name[17] = '0' + n % 10;
            CALL(0x3E, make(name));
        }
        say("on");
        for (;;) {
        }
    case 'f': /* no end of a file */
        h = make("B:\\BIG");
        for (;;) {
            CALL(0x40, h, LONG(buffer), LONG((long)sizeof buffer));
        }
    case 'r': /* and by way of handle 1 */
        h = make("B:\\BIG");
        CALL(0x46, h, 1);
        for (;;) {
            CALL(0x09, LONG("0123456789"));
        }
    case 'n': /* no end of files, one name for them all */
        for (;;) {
            CALL(0x3E, make("B:\\ONE"));
        }
    case 'm': /* no end of folders */
        for (;;) {
            CALL(0x39, LONG("B:\\F"));
        }
    case '0': /* the input is a file of zeros */
    case 'L': /* or of one line */
        h = CALL(0x3D, LONG("C:\\BIG"), 0);
        CALL(0x46, h, 0);
        buffer[0] = 200;
        CALL(*args == 'L' ? 0x0A : 0x08, LONG(buffer));
        say("back");
        CALL(0x4C, 0);
    case 'c': /* one character of what it is given */
        number(dos(0x08, 0, 0));
        CALL(0x4C, 0);
    case 'G': /* lines of what it is given, to its end */
        for (h = 0; h < 3; h++) {
            buffer[0] = 200;
            n = CALL(0x0A, LONG(buffer));
            say("[");
            buffer[2 + n] = 0;
            say((char *)buffer + 2);
            say("]");
        }
        CALL(0x4C, 0);
    case 'p': /* a program that is in none of very many folders */
        {
            static char name[256] = "NOSUCH", args[256];
            unsigned short words[7] = {2};

            *(long *)screens = 0xFF00;
            for (n = 0; "path="[n]; n++) {
                screens[4 + n] = "path="[n];
            }
            for (n = 9; n < 0xFE00; n += 4) {
                *(char *)(screens + n) = 'C';
                screens[n + 1] = ':';
                screens[n + 2] = '\\';
                screens[n + 3] = ';';
            }
            say("on");
            words[1] = (long)name >> 16;
            words[2] = (long)name;
            words[3] = (long)args >> 16;
            words[4] = (long)args;
            words[5] = (long)screens >> 16;
            words[6] = (long)screens;
            number(dos(0x4B, words, sizeof words));
            CALL(0x4C, 0);
        }
    case 'k': /* a key nobody presses */
        CALL(0x4C, (int)dos(0x08, 0, 0));
    case 'x': /* an instruction there is none of */
        asm volatile(".short 0x4AFC");
    case 'u': /* a call nobody answers */
        dos(0xF0, 0, 0);
    }
    CALL(0x4C, 1);
    return 1;
}
