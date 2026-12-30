/* The line editor and the history of HISTORY.X (S4), which takes calls of DOS
   for itself. On M0 the disk starts it (--bare --no-ask); on M3 the program is
   in \BIN and is started here. Every line is typed through _SKEYSET and read
   with _GETS. */
#define MARKER 0x45444954 /* EDIT */
#define TABLE 2000
#include "go.h"

static long iocs(long number, long d1, long d2)
{
    register long d0 asm("d0") = number;
    register long r1 asm("d1") = d1;
    register long r2 asm("d2") = d2;

    asm volatile("trap #15" : "+d"(d0), "+d"(r1), "+d"(r2) : : "a0", "a1", "cc", "memory");
    return d0;
}

/* The keys go down and up one after the other while the call waits. */
static const unsigned char *volatile todo;
static volatile int step;
extern void tick(void);
__asm__(".text\n.even\ntick:	movem.l %d0-%d7/%a0-%a6,-(%sp)\n	jsr type\n	movem.l (%sp)+,%d0-%d7/%a0-%a6\n	rte\n");

void type(void)
{
    unsigned char key;

    if (!todo || ++step < 2 || step & 1) {
        return;
    }
    key = *todo;
    if (step & 2) {
        if (key) {
            iocs(0x05, key, 0);
        } else {
            todo = 0;
        }
    } else {
        /* Shift and control stay until they are let go in the list. */
        if (key < 0x70) {
            iocs(0x05, key | 0x80, 0);
        }
        todo++;
    }
}

/* Keys by their numbers; $80 on top lets go. 0 ends. */
#define A 0x1E
#define B 0x2E
#define C 0x2C
#define D 0x20
#define X 0x2B
#define Y 0x16
#define RET 0x1D
#define BS 0x0F
#define TAB 0x10
#define ESC 0x01
#define DEL 0x37
#define HOME 0x36
#define UNDO 0x3A
#define ROLLUP 0x38
#define ROLLDOWN 0x39
#define LEFT 0x3B
#define UP 0x3C
#define RIGHT 0x3D
#define DOWN 0x3E
#define CLR 0x3F
#define INS 0x5E
#define SHIFT 0x70
#define CTRL 0x71
static const unsigned char lines[][17] = {
    {A, B, C, RET}, {D, A, B, RET}, {X, Y, RET}, {UP, RET}, {UP, UP, RET}, {UP, UP, UP, DOWN, RET},
    {D, UP, RET}, {A, UP, X, RET}, {A, B, C, D, LEFT, LEFT, X, RET}, {A, B, C, LEFT, LEFT, DEL, RET},
    {A, B, C, LEFT, INS, X, Y, INS, RET}, {A, B, C, BS, BS, D, RET}, {A, B, ESC, X, RET}, {A, B, C, CLR, D, RET},
    {A, B, C, HOME, X, RET}, {A, B, C, UNDO, D, RET}, {A, B, LEFT, LEFT, LEFT, RIGHT, X, RET}, {DOWN, X, RET},
    {ROLLUP, RET}, {ROLLDOWN, RET}, {UP, LEFT, X, RET}, {TAB, A, RET}, {0x63, RET}, {0x64, X, RET},
    {A, SHIFT, LEFT, SHIFT | 0x80, X, RET}, {A, B, C, CTRL, A, CTRL | 0x80, X, RET}, {A, B, CTRL, D, CTRL | 0x80, RET},
    {A, B, CTRL, X, CTRL | 0x80, Y, RET}, {A, SHIFT, D, SHIFT | 0x80, RET}, {UP, UP, UP, UP, UP, UP, UP, UP, UP, RET}};

static unsigned long cells(int row)
{
    unsigned long out = 0;
    int column, line;

    for (column = 0; column < 32; column++) {
        for (line = 0; line < 16; line++) {
            if (*(volatile unsigned char *)(0xE00000 + (row * 16 + line) * 128 + column)) {
                out |= 1UL << column;
                break;
            }
        }
    }
    return out;
}

int main(void)
{
    static unsigned char buf[44];
    static const char options[] = "\x15/D\\BIN\\ /SH2,8,4 /BB";
    unsigned short a[7] = {0, (unsigned long)"A:\\BIN\\HISTORY.X" >> 16, (unsigned long)"A:\\BIN\\HISTORY.X",
        (unsigned long)options >> 16, (unsigned long)options, 0, 0};
    long s;
    int i, j;

    begin();
    s = CALL(0x3D, LONG("A:\\BIN\\HISTORY.X"), 0);
    if (s >= 0) {
        CALL(0x3E, s);
        go(0xFF4B, a);
        W32(0xFEC) = seen[0];
    }
    CALL(0x25, 0xFFF1, LONG(onctrl));
    {
        register long d0 asm("d0") = 0x6C;
        register long d1 asm("d1") = 1;
        register void *a1 asm("a1") = tick;

        asm volatile("trap #15" : "+d"(d0), "+d"(d1), "+a"(a1) : : "d2", "a0", "cc", "memory");
    }
    for (i = 0; i < sizeof lines / sizeof *lines; i++) {
        unsigned short w[7] = {(unsigned long)buf >> 16, (unsigned long)buf};

        CALL(0x0C, 0xFE);
        for (j = 0; j < 44; j++) {
            buf[j] = 0;
        }
        buf[0] = 40;
        CALL(0x23, 10, 2);
        CALL(0x23, 3, 0, 5);
        step = -8;
        todo = lines[i];
        go(0xFF0A, w);
        while (todo) {
        }
        note(0xCC000000 | i);
        note(which);
        note(seen[0]);
        for (j = 0; j < 12; j += 4) {
            note(*(unsigned long *)(buf + j));
        }
        s = CALL(0x20, LONG(0));
        note(W32(0x974));
        note(cells(5));
        note(cells(6));
        CALL(0x20, LONG(s));
    }
    CALL(0x20, 0, 0);
    finish();
}
