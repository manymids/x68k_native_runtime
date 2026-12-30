/* Program files through _EXEC (T-LOAD-001 to 003). The same file runs on M0
   and on M3. $FE4 holds the address of the table, $FE8 its length, and $FE0
   gets `LOAD` at the end. Each file is made here, loaded with mode 1, looked
   at, and run with mode 4 from its first byte. */
#define MARKER 0x4C4F4144
#include "../exec/common.h"

#define CODE ((long)(child_end - child_x))

static unsigned char file[0x400];
static unsigned long child;

static void mark(int step)
{
    note(0x53540000 + step);
}

static void wide(unsigned char *at, unsigned long value)
{
    at[0] = value >> 24;
    at[1] = value >> 16;
    at[2] = value >> 8;
    at[3] = value;
}

/* From the child's block, or as it is. */
static long place(unsigned long v)
{
    return child && v >= child && v < child + 0x10000 ? 0xC0000000 + (long)(v - child) : (long)v;
}

static int blocks(void)
{
    unsigned long m = W32(0x1C04);
    int count = 0;

    while (m && count < 60) {
        count++;
        m = ((unsigned long *)m)[3];
    }
    return count;
}

static unsigned long last(void)
{
    unsigned long m = me;

    while (((unsigned long *)m)[3]) {
        m = ((unsigned long *)m)[3];
    }
    return m;
}

static int usual;

static void try(int step, const char *name, unsigned long kind)
{
    unsigned short four[3];
    unsigned long *b, end = (((unsigned long *)me)[2] + 15) & ~15UL;
    int i;

    mark(step);
    for (i = 0; i < 8; i++) {
        mailbox[i] = 0x55555555;
    }
    child = 0;
    exec(1, (void *)((unsigned long)name | kind << 24), "\002ab", 0);
    if (regs[0] < 0) {
        long most = CALL(0x48, LONG(0xFFFFFF));

        /* With no room, what _MALLOC says. */
        note(blocks() == usual && regs[0] == most ? 0x46554C4C : regs[0]);
#ifdef BROKEN
        note(blocks() - usual);
#endif
        note(dos(0x51, 0, 0) - 16 == me);
        /* M0 keeps the block of some files it refuses. XNR does not
           (LOAD-003), so the table leaves it out. */
        while (blocks() > usual) {
            CALL(0x49, LONG(W32(0x1C04) ? last() + 16 : 0));
        }
        return;
    }
    child = dos(0x51, 0, 0) - 16;
    b = (unsigned long *)child;
    note(place(regs[0]));
    note(place(regs[8]));
    note(place(regs[9]));
    note(child == end ? 0 : b[0] + 0x20 == child ? 1 : child - W32(0x1C00));
    note(b[2] == W32(0x1C00) && b[2] - child > 0x10000 ? 0x544F50 : b[2] - child);
    note(b[12] - child);                          /* BSS, heap, stack */
    note(b[13] - child);
    note(b[14] - child);
    for (i = 0; i < 6; i++) {                     /* what follows the code */
        unsigned long at = child + 0x100 + CODE + i * 4;

        note(at < (unsigned long)regs[9] ? place(*(unsigned long *)at) : 0);
    }
    four[0] = 4;
    four[1] = (child + 0x100) >> 16;
    four[2] = child + 0x100;
    exec_call(four, 6);
    note(regs[0]);
    for (i = 0; i < 6; i++) {
        note(i == 3 ? mailbox[i] - (long)me : i == 4 ? mailbox[i] == ((long *)me)[4] : place(mailbox[i]));
    }
    note(place(mailbox[7]));
    note(blocks() - usual);
}

struct head {
    int mode;
    unsigned long base, entry, data, bss, reloc, bind;
};

/* An X file: the code, data that names the base, and where it does so. */
static long make(struct head h)
{
    unsigned char *at = file + 64;
    long i;

    for (i = 0; i < (long)sizeof file; i++) {
        file[i] = 0;
    }
    file[0] = 'H';
    file[1] = 'U';
    file[3] = h.mode;
    wide(file + 4, h.base);
    wide(file + 8, h.entry);
    wide(file + 12, CODE);
    wide(file + 16, h.data);
    wide(file + 20, h.bss);
    wide(file + 24, h.reloc);
    wide(file + 60, h.bind);
    for (i = 0; i < CODE; i++) {
        *at++ = child_x[i];
    }
    wide(at, h.base);
    wide(at + 4, h.base + CODE);
    wide(at + 8, 0x11112222);
    wide(at + 12, h.base + 0x20);
    at += 16;
    /* Three longs: the first, the next, and one past a long distance. */
    at[1] = CODE;
    at[3] = 4;
    at[5] = 1;
    at[9] = 8;
    return 64 + CODE + 16 + 10;
}

#define X(step, ...) put("T.X", file, make((struct head){__VA_ARGS__})); try(step, "T.X", 0)

int main(void)
{
    long n, a, b;

    me = dos(0x51, 0, 0) - 16;
    CALL(0x0E, 2);
    CALL(0x39, LONG("\\XNRL"));
    CALL(0x3B, LONG("\\XNRL"));
    usual = blocks();

    X(1, 0, 0, 0, 16, 0x20, 10, 0);
    X(2, 0, 0x1000, 0x1000, 16, 0x20, 10, 0);     /* linked for another place */
    X(3, 0, 0x1000, 0x1004, 16, 0, 10, 0);
    X(4, 1, 0, 0, 16, 0x20, 10, 0);               /* smallest room, and the top */
    X(5, 2, 0, 0, 16, 0x20, 10, 0);
    X(6, 3, 0, 0, 16, 0x20, 10, 0);
    X(7, 0, 0, 0, 16, 0x20, 0, 0);                /* no relocation */
    X(8, 0, 0, 0, 16, 0x20, 4, 0);

    /* With a small room below the large one. */
    a = CALL(0x48, LONG(0x3FF0));
    b = CALL(0x48, LONG(0x10));
    CALL(0x49, LONG(a));
    usual++;
    X(32, 0, 0, 0, 16, 0x20, 10, 0);
    X(33, 1, 0, 0, 16, 0x20, 10, 0);
    X(34, 2, 0, 0, 16, 0x20, 10, 0);
    X(35, 3, 0, 0, 16, 0x20, 10, 0);
    X(36, 1, 0, 0, 16, 0x4000, 10, 0);
    X(37, 2, 0, 0, 16, 0x1000000, 10, 0);
    CALL(0x49, LONG(b));
    usual--;

    /* Raw files. */
    put("T.R", child_x, CODE);
    try(10, "T.R", 0);
    make((struct head){0, 0, 0, 16, 0, 0, 0});
    put("T.R", file + 64, 0x200);
    try(11, "T.R", 0);
    put("T.R", file, 0x100);                      /* an X file by another name */
    mark(12);
    exec(3, "T.R", file, file + 0x400);
    note(regs[0]);
    note(((long *)file)[0]);
    put("T.R", "", 0);
    try(13, "T.R", 0);
    put("T.R", child_x, CODE);
    n = make((struct head){0, 0, 0, 16, 0x20, 10, 0});
    put("T.X", file, n);
    try(14, "T.R", 1);                            /* the kind in the top byte */
    try(15, "T.R", 3);
    try(16, "T.X", 3);
    mark(17);
    exec(3, (void *)((unsigned long)"T.X" | 1UL << 24), file, file + 0x400);
    note(regs[0]);
    note(((long *)file)[0]);

    /* Files that are no programs. */
    n = make((struct head){0, 0, 0, 16, 0x20, 10, 0});
#ifdef BROKEN /* M0 loads these. XNR refuses them (LOAD-003). */
    put("T.X", file, n - 1);
    try(20, "T.X", 0);
#endif
    put("T.X", file, 64 + 20);
    try(21, "T.X", 0);
    put("T.X", file, 63);
    try(22, "T.X", 0);
    put("T.X", file, 64);
    try(23, "T.X", 0);
    put("T.X", "", 0);
    try(24, "T.X", 0);
    file[1] = 'V';
    put("T.X", file, n);
    try(25, "T.X", 0);
    X(26, 0, 0, 0, 16, 0x1000000, 10, 0);         /* too large */
    X(27, 0, 0, 0, 0x1000000, 0, 10, 0);
    X(28, 0, 0, 0, 16, 0x7FFFFFF0, 10, 0);
#ifdef BROKEN
    X(29, 0, 0, 1, 16, 0x20, 10, 0);              /* an odd start */
    X(30, 0, 0, 0x8000, 16, 0x20, 10, 0);         /* a start outside */
    X(31, 0, 0x1000, 0, 16, 0x20, 10, 0);
#endif

    CALL(0x41, LONG("T.X"));
    CALL(0x41, LONG("T.R"));
    put("DATA", "q", 1);
    note(CALL(0x3D, LONG(" DATA"), 0));           /* a space before a name */
    note(CALL(0x3E, 5));
    note(CALL(0x41, LONG("DATA")));
    CALL(0x3B, LONG("\\"));
    note(CALL(0x3A, LONG("XNRL")));
    finish();
}
