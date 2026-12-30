/* What a character driver of CONFIG.SYS is asked (DOS-007, W6.3). */
#define MARKER (0x43484130 + PART) /* CHA1 */
#define TABLE 6000
#include "../exec/common.h"
#include "driver.h"

#if PART == 6
/* What is not plain text, from the device as standard input. */
static void letters(const char *text)
{
    long s = super(), i;

    for (i = 0; i < 10; i++) {
        header[264 + i] = text[i];
    }
    W16(header + 274) = 0;
    CALL(0x20, LONG(s));
}

int main(void)
{
    long h, i;

    find("XNRCHAR ");
    begin_log();
    h = CALL(0x3D, LONG("XNRCHAR"), 2);
    CALL(0x46, h, 0);
    /* 0 is that there is nothing yet. */
    letters("\0ABCDEFGHI");
    step(1, CALL(0x0B));
    step(2, CALL(0x06, 0xFF));
    step(3, CALL(0x06, 0xFE));
    letters("\x0E" "A\x1A" "B\nC\x10" "D\x13" "E");
    for (i = 0; i < 10; i++) {
        step(6, CALL(0x07));
    }
    for (i = 0; i < 10; i++) {
        step(7, CALL(0x08));
    }
    for (i = 0; i < 10; i++) {
        step(8, CALL(0x06, 0xFF));
    }
    letters("\tA\x1A" "BC\x08" "D\x1BZ\r");
    buffer[0] = 20;
    for (i = 1; i < 32; i++) buffer[i] = 0;
    step(9, CALL(0x0A, LONG(buffer)));
    for (i = 0; i < 6; i++) note(((long *)buffer)[i]);
    letters("\x82\xA0" "AB\x08\x08" "CDE\r");
    buffer[0] = 20;
    for (i = 1; i < 32; i++) buffer[i] = 0;
    step(10, CALL(0x0A, LONG(buffer)));
    for (i = 0; i < 6; i++) note(((long *)buffer)[i]);
    letters("AB\x03" "CDEFGH\r");
    for (i = 0; i < 4; i++) {
        step(11, CALL(0x07));
    }
    letters("AB\x03" "CDEFGH\r");
    /* The next would end the program. */
    for (i = 0; i < 2; i++) {
        step(12, CALL(0x08));
    }
    finish();
}

#elif PART == 7
/* NUL in the place of the console. */
int main(void)
{
    long h, i;

    find("XNRCHAR ");
    begin_log();
    h = CALL(0x3D, LONG("NUL"), 2);
    CALL(0x46, h, 1);
    CALL(0x23, 3, 5, 6);
    step(1, CALL(0x02, 'r'));
    step(2, CALL(0x09, LONG("pq\r\n")));
    step(3, CALL(0x09, LONG("")));
    step(4, CALL(0x06, 's'));
    step(5, CALL(0x1D, 't', 1));
    step(6, CALL(0x1E, LONG("uv"), 1));
    step(7, CALL(0x40, 1, LONG("wx"), LONG(2)));
    step(8, CALL(0x23, 3, -1, -1));
    CALL(0x46, h, 0);
    step(9, CALL(0x0B));
    step(10, CALL(0x06, 0xFF));
    step(11, CALL(0x06, 0xFE));
    step(12, CALL(0x3F, 0, LONG(buffer), LONG(4)));
    step(13, CALL(0x1B, 0));
    /* `_GETCHAR` and `_GETS` never come back on M0. */
    finish();
}

#elif PART == 8
/* A driver that calls another through DOS in the middle of a request: the
   request is as it was. */
int main(void)
{
    static const char *const names[] = {"XNRNEST ", "AUX     "};
    long h, i, k, s;

    h = CALL(0x3D, LONG("XNRNEST"), 2);
    note(h);
    note(CALL(0x1D, 'a', h));
    note(CALL(0x40, h, LONG("bc"), LONG(2)));
    note(CALL(0x1E, LONG("de"), h));
    for (k = 0; k < 2; k++) {
        unsigned char *log;

        find(names[k]);
        s = super();
        log = *(unsigned char **)(header + 22);
        note(*(long *)(header + 26));
        for (i = 1; i < *(long *)(header + 26); i++) {
            note(log[i * 64 + 2]);
            if (log[i * 64 + 2] == 8) {
                note(*(long *)(log + i * 64 + 18));
            }
            /* what it has at the end */
            note(log[i * 64 + 34]);
            note(*(long *)(log + i * 64 + 14) == *(long *)(log + i * 64 + 46));
            note(*(long *)(log + i * 64 + 18) == *(long *)(log + i * 64 + 50));
        }
        CALL(0x20, LONG(s));
    }
    finish();
}

#elif PART == 9
/* The same driver in the place of the console: the character that DOS keeps
   for it is still there after the other one was asked. */
int main(void)
{
    long h, i, s;

    find("XNRNEST ");
    CALL(0x23, 3, 0, 4);
    h = CALL(0x3D, LONG("XNRNEST"), 2);
    CALL(0x46, h, 1);
    s = super();
    for (i = 0; i < 24; i++) {
        header[166 + i] = 0;
    }
    note(*(long *)(header + 26));
    CALL(0x20, LONG(s));
    note(CALL(0x02, 'r'));
    note(CALL(0x09, LONG("pq")));
    note(CALL(0x06, 's'));
    note(CALL(0x1D, 't', 1));
    note(CALL(0x1E, LONG("uv"), 1));
    note(CALL(0x40, 1, LONG("wx"), LONG(2)));
    s = super();
    note(*(long *)(header + 26));
    for (i = 0; i < 24; i++) {
        note(header[166 + i]);
    }
    CALL(0x20, LONG(s));
    finish();
}

#elif PART >= 3
static void longs(const void *at, int count)
{
    const long *from = at;

    while (count--) {
        note(*from++);
    }
}

/* The device in the place of the console: 3 as standard output, 4 as standard
   input, 5 as both. */
int main(void)
{
    long h, i;

    find("XNRCHAR ");
    begin_log();
    CALL(0x23, 3, 0, 4);
    h = CALL(0x3D, LONG("XNRCHAR"), 2);
#if PART != 4
    CALL(0x46, h, 1);
#endif
#if PART != 3
    CALL(0x46, h, 0);
#endif
    for (i = 0; i < 2; i++) {
#if PART == 3
        step(1, CALL(0x02, 'r'));
        step(2, CALL(0x09, LONG("pq\r\n")));
        step(3, CALL(0x09, LONG("")));
        step(4, CALL(0x06, 's'));
        step(5, CALL(0x1D, 't', 1));
        step(6, CALL(0x1E, LONG("uv"), 1));
        step(7, CALL(0x40, 1, LONG("wx"), LONG(2)));
        step(8, CALL(0x23, 0, 'y'));
        step(9, CALL(0x23, 1, LONG("z")));
        step(12, CALL(0x02, 0x1A));
        step(13, CALL(0x02, 0x88));
        step(14, CALL(0x02, 0x9F));
#else
        step(20, CALL(0x01));
        step(21, CALL(0x07));
        step(22, CALL(0x08));
        step(23, CALL(0x06, 0xFF));
        step(24, CALL(0x06, 0xFE));
        step(25, CALL(0x0B));
        buffer[0] = 20;
        for (h = 1; h < 32; h++) buffer[h] = 0;
        step(26, CALL(0x0A, LONG(buffer)));
        longs(buffer, 6);
        step(27, CALL(0x0C, 0x08));
        step(28, CALL(0x0C, 0x06, 0xFF));
        step(29, CALL(0x1B, 0));
        step(30, CALL(0x3F, 0, LONG(buffer), LONG(4)));
        buffer[0] = 3;
        for (h = 1; h < 32; h++) buffer[h] = 0;
        step(31, CALL(0x0A, LONG(buffer)));
        longs(buffer, 3);
        ready(0);
        step(32, CALL(0x0B));
        step(33, CALL(0x06, 0xFF));
        step(34, CALL(0x06, 0xFE));
        ready(1);
#endif
        /* and the same again, raw */
#if PART == 4
        CALL(0x44, 1, 0, 0x20);
#else
        CALL(0x44, 1, 1, 0x20);
#endif
        begin_log();
    }
    finish();
}

#elif PART == 2
/* What ends a line or a transfer, and AUX as a driver of its own. */
static void letters(const char *text)
{
    long s = super(), i;

    for (i = 0; i < 10; i++) {
        header[264 + i] = text[i];
    }
    W16(header + 274) = 0;
    CALL(0x20, LONG(s));
}

static void look(void)
{
    int i;

    for (i = 0; i < 4; i++) {
        note(((long *)buffer)[i]);
        ((long *)buffer)[i] = 0;
    }
}

int main(void)
{
    static const char mixed[] = "a\r\nb\032c\td";
    long h, k;

    find("AUX     ");
    show_init();
    begin_log();
    step(1, h = CALL(0x3D, LONG("AUX"), 2));
    letters("AB\r\nCD\032EFG");
    step(2, CALL(0x3F, h, LONG(buffer), LONG(10)));
    look();
    letters("AB\r\nCD\032EFG");
    buffer[0] = 9;
    step(3, CALL(0x1C, LONG(buffer), h));
    look();
    buffer[0] = 9;
    step(4, CALL(0x1C, LONG(buffer), h));
    look();
    step(5, CALL(0x40, h, LONG(mixed), LONG(8)));
    step(6, CALL(0x1E, LONG(mixed), h));
    step(7, CALL(0x44, 1, h, 0x20));
    letters("AB\r\nCD\032EFG");
    step(8, CALL(0x3F, h, LONG(buffer), LONG(10)));
    look();
    buffer[0] = 9;
    step(9, CALL(0x1C, LONG(buffer), h));
    look();
    step(10, CALL(0x40, h, LONG(mixed), LONG(8)));
    step(11, k = CALL(0x45, h));
    step(12, CALL(0x44, 0, k));
    step(13, CALL(0x44, 1, k, 0));
    step(14, CALL(0x44, 0, h));
    step(15, CALL(0x44, 1, k, 0xFF));
    step(16, CALL(0x44, 0, h));
    step(17, CALL(0x44, 2, h, LONG(buffer), LONG(4)));
    step(18, CALL(0x44, 3, h, LONG(buffer), LONG(4)));
    step(19, CALL(0x3E, h));
    step(20, CALL(0x3E, k));
    step(21, CALL(0x44, 0, 3));
    letters("AB\r\nCD\032EFG");
    step(22, CALL(0x03));
    step(23, CALL(0x04, 'x'));
    step(24, CALL(0x12));
    step(25, CALL(0x13));
    step(26, CALL(0x1B, 3));
    step(27, CALL(0x40, 3, LONG("ab"), LONG(2)));
    step(28, CALL(0x3F, 3, LONG(buffer), LONG(2)));
    step(29, CALL(0x44, 6, 3));
    ready(0);
    step(30, CALL(0x12));
    step(31, CALL(0x13));
    ready(1);
    letters("AB\032CD\nEF\r\n");
    step(32, CALL(0x3F, 3, LONG(buffer), LONG(9)));
    look();
    step(33, CALL(0x3F, 3, LONG(buffer), LONG(9)));
    look();
    step(34, h = CALL(0x3D, LONG("AUX.TXT"), 0));
    step(35, CALL(0x44, 6, h));
    step(36, CALL(0x44, 7, h));
    step(37, CALL(0x44, 2, h, LONG(buffer), LONG(4)));
    step(38, CALL(0x3E, h));
    finish();
}
#else
int main(void)
{
    long h, i;

    find("XNRCHAR ");
    /* INIT: the packet, the registers, what follows its arguments */
    note(0x494E4954);
    show_init();
    begin_log();
    step(1, h = CALL(0x3D, LONG("XNRCHAR"), 2));
    step(2, CALL(0x44, 0, h));
    step(3, CALL(0x44, 6, h));
    step(4, CALL(0x44, 7, h));
    step(5, CALL(0x40, h, LONG("hello world"), LONG(11)));
    step(6, CALL(0x1D, 'x', h));
    step(7, CALL(0x1E, LONG("text"), h));
    step(8, CALL(0x1B, h));
    step(9, CALL(0x3F, h, LONG(buffer), LONG(5)));
    note(*(long *)buffer); note(*(long *)(buffer + 4));
    step(10, CALL(0x3F, h, LONG(buffer), LONG(30)));
    for (i = 0; i < 8; i++) note(((long *)buffer)[i]);
    buffer[0] = 20;
    step(11, CALL(0x1C, LONG(buffer), h));
    for (i = 0; i < 8; i++) note(((long *)buffer)[i]);
    step(12, CALL(0x44, 2, h, LONG(buffer), LONG(4)));
    step(13, CALL(0x44, 3, h, LONG(buffer), LONG(4)));
    step(14, CALL(0x42, h, LONG(0), 0));
    step(15, CALL(0x57, h, LONG(0)));
    step(16, CALL(0x44, 1, h, 0x20));
    step(17, CALL(0x40, h, LONG("hello world"), LONG(11)));
    step(18, CALL(0x3F, h, LONG(buffer), LONG(5)));
    step(19, CALL(0x44, 0, h));
    step(20, CALL(0x44, 1, h, 0));
    step(21, CALL(0x40, h, LONG(""), LONG(0)));
    ready(0);
    step(22, CALL(0x44, 6, h));
    step(23, CALL(0x44, 7, h));
    ready(1);
    step(24, CALL(0x7A, 0));
    step(25, CALL(0x1F, 0));
    step(26, CALL(0x3E, h));
    /* other ways to it */
    step(30, h = CALL(0x3C, LONG("xnrchar"), 0x20));
    step(31, CALL(0x40, h, LONG("ab"), LONG(2)));
    step(32, CALL(0x3E, h));
    step(33, h = CALL(0x3D, LONG("B:\\XNRCHAR.TXT"), 1));
    step(34, CALL(0x3F, h, LONG(buffer), LONG(2)));
    step(35, CALL(0x40, h, LONG("ab"), LONG(2)));
    step(36, CALL(0x3E, h));
    step(37, h = CALL(0x3D, LONG("XNRCHAR"), 0));
    step(38, CALL(0x40, h, LONG("ab"), LONG(2)));
    step(39, CALL(0x3F, h, LONG(buffer), LONG(2)));
    step(40, CALL(0x3E, h));
    step(41, CALL(0x4E, LONG(buffer), LONG("XNRCHAR"), 0x20));
    step(42, CALL(0x41, LONG("XNRCHAR")));
    step(43, CALL(0x43, LONG("XNRCHAR"), 0xFFFF));
    step(44, h = CALL(0x3D, LONG("XNRCHA"), 0));
    finish();
}
#endif
