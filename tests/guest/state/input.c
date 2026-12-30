/* The calls of DOS that read the console, beyond state.c (IOCS-003, T-DOS-003):
   lines with two-byte characters, a file for handle 0, and changes between a
   file and the keyboard. The guest puts the keys in the buffer itself. The same
   file runs on M0, without the Japanese input program, and on M3. $FE4 holds
   the address of the table, $FE8 its length, and $FE0 gets `INPT`. */
#define MARKER 0x494E5054
#define TABLE 4000
#include "../exec/common.h"

#define W16(address) (*(volatile unsigned short *)(address))
#define COUNT 0x812
#define NEWEST 0x814
#define BUFFER 0x81C

static unsigned char line[260];
static long save;

static long iocs(long number, long value)
{
    register long d0 asm("d0") = number;
    register long d1 asm("d1") = value;

    asm volatile("trap #15" : "+d"(d0), "+d"(d1) : : "d2", "a0", "a1", "a2", "cc", "memory");
    return d0;
}

static void push(unsigned short word)
{
    unsigned long at = W32(NEWEST) + 2;

    if (at >= BUFFER + 128) {
        at = BUFFER;
    }
    W16(at) = word;
    W32(NEWEST) = at;
    W16(COUNT) = W16(COUNT) + 1;
}

static void keys(const char *text)
{
    while (*text) {
        push((unsigned char)*text++);
    }
}

static void empty(void)
{
    while (iocs(1, 0)) {
        iocs(0, 0);
    }
}

/* Each step starts at the left of a new line. */
static void mark(int step)
{
    empty();
    CALL(0x02, '\r');
    CALL(0x02, '\n');
    note(0x53540000 + step);
}

/* _GETS: the answer, the buffer, the column after it and the keys left. */
static void gets_(int size)
{
    int i;

    for (i = 0; i < 24; i++) {
        line[i] = 0xAA;
    }
    line[0] = size;
    note(CALL(0x0A, LONG(line)));
    /* What is behind the 0 at the end is no answer. */
    for (i = line[1] + 3; i < 24; i++) {
        line[i] = 0;
    }
    for (i = 0; i < 16; i += 4) {
        note(*(long *)(line + i));
    }
    note(iocs(0x23, -1) >> 16);
    note(W16(COUNT));
}

static void redirect(const char *text, long count)
{
    long h = CALL(0x3C, LONG("INPUT.TXT"), 0x20);

    CALL(0x40, h, LONG(text), LONG(count));
    CALL(0x3E, h);
    h = CALL(0x3D, LONG("INPUT.TXT"), 0);
    CALL(0x46, h, 0);
    CALL(0x3E, h);
}

static void keyboard(void)
{
    CALL(0x46, save, 0);
}

int main(void)
{
    static const unsigned short words[] = {0x1FF, 0x1FE, 0x2FF, 0xFFFF, 0xFFFE, 0x141};
    static const char text[] = "ab\r\nc\x08" "d\r\n\x82\xa0z\r\n\tq\x1b" "e\r\nabcdefgh\r\nij\r\nk\x1a" "m\r\n\0\0r\0est\r\n";
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    save = CALL(0x45, 0);

    /* _INPOUT looks at the low byte only. */
    for (i = 0; i < 6; i++) {
        mark(0x10 + i);
        push(0x1E61);
        note(CALL(0x06, words[i]));
        note(iocs(0x23, -1) >> 16);
        note(W16(COUNT));
        note(CALL(0x06, 0xFF));
        note(CALL(0x06, 0xFF));
    }

    /* Sizes, and characters of two bytes: they go in and come back whole. */
    mark(0x20);
    keys("abc\r");
    gets_(3);
    mark(0x21);
    keys("\r");
    gets_(0);
    mark(0x22);
    keys("a\x82\xa0" "b\r");
    gets_(4);
    mark(0x23);
    keys("\x82\xa0\x08\r");
    gets_(10);
    mark(0x24);
    keys("a\x82\xa0\x08\x08" "b\r");
    gets_(10);
    mark(0x25);
    keys("\x82\xa0" "b\r");
    gets_(3);
    mark(0x26);
    keys("\x82\rz\r");
    gets_(10);
    mark(0x27);
    keys("\x82\xa0" "a\xe0\x40\x08\xb1\x08\x08" "c\r");
    gets_(10);
    mark(0x28);
    keys("\x82\xa0\xb1\xb2\x08\r");
    gets_(10);

    /* Control characters. TAB is left out: M0 finishes the name of a file. */
    mark(0x30);
    keys("\x01x\x7fy\r");
    gets_(20);
    mark(0x31);
    keys("\x08\x08u\r");
    gets_(20);
    mark(0x32);
    keys("ab\x82\xa0\x15" "c\r");
    gets_(20);
    mark(0x33);
    push('a');
    push(0x6800);                                 /* F6: ESC E */
    push('b');
    push('\r');
    gets_(20);
    mark(0x34);
    push('a');
    push(0x5E00);                                 /* INS: ESC P */
    push('d');
    push('\r');
    gets_(20);

    /* A file for handle 0. It has no look ahead, and the keys stay. */
    mark(0x40);
    redirect(text, sizeof text - 1);
    push(0x1E4B);
    note(dos(0x0B, 0, 0));
    note(CALL(0x06, 0xFE));
    note(CALL(0x06, 0xFF));
    note(CALL(0x06, 0xFE));
    note(dos(0x08, 0, 0));
    note(dos(0x07, 0, 0));
    gets_(10);
    gets_(10);
    gets_(10);
    gets_(4);
    gets_(3);
    gets_(10);
    note(dos(0x01, 0, 0));
    note(CALL(0x0C, 8));
    note(CALL(0x0C, 6, 0xFE));
    note(dos(0x0B, 0, 0));
    note(W16(COUNT));
    keyboard();
    note(dos(0x0B, 0, 0));
    note(CALL(0x06, 0xFF));
    note(CALL(0x06, 0xFF));

    /* Looks on one side and the change to the other. */
    mark(0x41);
    redirect("xy", 2);
    note(dos(0x0B, 0, 0));
    note(CALL(0x06, 0xFE));
    keyboard();
    push(0x1E4B);
    note(CALL(0x06, 0xFF));
    note(CALL(0x06, 0xFF));
    mark(0x42);
    push(0x6300);                                 /* F1: ESC S */
    note(CALL(0x06, 0xFF));
    redirect("pq", 2);
    note(CALL(0x06, 0xFF));
    note(CALL(0x06, 0xFF));
    keyboard();
    note(CALL(0x06, 0xFF));
    note(CALL(0x06, 0xFF));
    mark(0x43);
    push(0x264C);
    note(dos(0x0B, 0, 0));
    redirect("mn\r\n", 4);
    gets_(10);
    keyboard();
    note(CALL(0x06, 0xFF));

    /* The end of a file, for the calls that come back from it on M0. */
    mark(0x44);
    redirect("ab", 2);
    note(dos(0x08, 0, 0));
    note(dos(0x08, 0, 0));
    note(dos(0x0B, 0, 0));
    note(CALL(0x06, 0xFF));
    note(CALL(0x06, 0xFE));
    note(CALL(0x06, 0xFF));
    keyboard();
    CALL(0x41, LONG("INPUT.TXT"));
    empty();
    finish();
    return 0;
}
