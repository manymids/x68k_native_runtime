/* EXEC through Human68k's DOS calls (T-DOS-005). The same file runs on M0 and
   on M3. $FE4 holds the address of the table, $FE8 its length, and $FE0 gets
   `EXEC` at the end. The parent writes the child to a file and starts it in
   every way the OS has; the child keeps its registers and its PSP.

   Addresses are kept by what they are: from the child's block, from the
   parent's block, or from the parent's stack at the call. */
#include "common.h"

static unsigned long child;
static unsigned long parent;
static unsigned char env[64] = {0, 0, 0, 64, 'A', '=', 'B', 0, 0};
static char line[100];
static char name[100];
static long freed;

static void mark(int step)
{
    note(0x53540000 + step); /* ST */
}

static long place(unsigned long v)
{
    unsigned long own = ((unsigned long *)me)[2];

    if (v - before + 64 < 128) {
        return 0x50000000 + (long)(v - before);
    }
    if (v >= me && v < own) {
        return 0xA0000000 + (v - me);
    }
    if (child && v >= child && v <= child + 0x2000) {
        return 0xC0000000 + (v - child);
    }
    if (child && v >= own && v < child) {         /* between: a child's child is further */
        return 0xB0000000 + (child - v);
    }
    if (v == ((unsigned long *)me)[4]) {
        return 0xE0000000;
    }
    return v;
}

static void walk(void)
{
    unsigned long m = me;
    int count = 0;

    while (m && count++ < 20) {
        unsigned long *b = (unsigned long *)m;

        note(m == me ? 0 : place(m));
        note(b[2] == W32(0x1C00) ? 0x544F50 : b[2] - m); /* TOP */
        note(b[1] == me ? 1 : b[1] == parent ? 2 : (b[1] >> 24) ? (long)(0x40000000 + (b[1] >> 24)) : 3);
        m = b[3];
    }
    note(0x57414C4B);
}

/* What the parent finds after a child: registers (D1 is the OS's own),
   processes, chain, folder, handles. */
static void after(int step)
{
    int i;
    long h;

    mark(step);
    note(place(regs[0]));
    for (i = 2; i < 16; i++) {
        note(place(regs[i]));
    }
    note(place(W32(0x1CAA)));
    note(dos(0x51, 0, 0) - 16 == me);
    walk();
    CALL(0x47, 0, LONG(line));
    note(((long *)line)[0]);
    note(((long *)line)[1]);
    h = CALL(0x45, 5);                            /* _DUP: the next handle */
    note(h);
    CALL(0x3E, h);
    note(CALL(0x42, 5, LONG(0), 1));
    note(dos(0x4D, 0, 0));                        /* _WAIT */
    CALL(0x3B, LONG("\\XNRE"));
}

/* The child's registers and PSP. */
static void seen(void)
{
    long *psp = mailbox + 8;
    int i;

    for (i = 0; i < 8; i++) {
        note(place(mailbox[i]));
    }
    note(place(psp[0]));
    note(place(psp[1]));
    note(psp[2] == W32(0x1C00));
    note(psp[3]);
    note(place(psp[4]));
    note(place(psp[5]));
    note(psp[6] == ((long *)me)[6]);
    note(psp[7] == ((long *)me)[7]);
    for (i = 8; i < 16; i++) {
        note(place(psp[i]));
    }
    note(psp[16] == psp[18]);                     /* the SSP, twice */
    note(psp[17] >> 16);                          /* SR */
    note(psp[24]);
    for (i = 32; i < 64; i++) {
        note(psp[i]);
    }
    for (i = 72; i < 78; i++) {
        note(place(mailbox[i]));
    }
}

static void run(int step, int mode, const char *file, const char *cmd, const void *environment)
{
    int i;

    for (i = 0; i < 100; i++) {
        mailbox[i] = 0x55555555;
    }
    exec(mode, file, cmd, environment);
    if (mailbox[1] != 0x55555555) {
        child = mailbox[1];
    }
    after(step);
}

static unsigned char paths[64] = {0, 0, 0, 64, 'p', 'a', 't', 'h', '=', '\\', 'Q', ';', '\\', 'X', 'N', 'R', 'E', 0, 0};
static const void *path;

/* Mode 2: one line into a name that is there and a command line. */
static void look(const char *text)
{
    int i;

    for (i = 0; i < 100; i++) {
        line[i] = 0;
        name[i] = 0;
    }
    for (i = 0; text[i]; i++) {
        name[i] = text[i];
    }
    exec(2, name, line, path);
    note(regs[0]);
    for (i = 0; i < 5; i++) {
        note(((long *)name)[i]);
    }
    note(((long *)line)[0]);
    note(((long *)line)[1]);
}

int main(void)
{
    unsigned short four[3];
    unsigned long entry, at, size;
    int i;

    setup();
    parent = ((unsigned long *)me)[1];
    run(1, 0, "CHILD.X", "\005Rabcd", 0);
    seen();
    run(2, 0, "\\XNRE\\CHILD.X", "\001X", env);
    note(place(mailbox[4]));
    note(place(mailbox[8 + 4]));

    run(3, 0, "CHILD.X", "\001K", 0);             /* it stays */
    CALL(0x49, LONG(0));
    walk();
    freed = CALL(0x49, LONG(child + 16));
    note(freed);
    walk();

    /* Load only, then run what was loaded. */
    run(4, 1, "CHILD.X", "\001N", 0);
    entry = regs[0];
    child = entry - 0x100;
    mark(5);
    note(place(regs[0]));
    for (i = 8; i < 13; i++) {
        note(place(regs[i]));
    }
    walk();
    four[0] = 4;
    four[1] = entry >> 16;
    four[2] = entry;
    for (i = 0; i < 100; i++) {
        mailbox[i] = 0x55555555;
    }
    exec_call(four, 6);
    after(6);
    seen();

    /* Load at a place. */
    at = CALL(0x48, LONG(0x400));
    child = 0;
    mark(7);
    exec(3, "CHILD.X", (void *)at, (void *)(at + 0x400));
    size = regs[0];
    note(size);
    note(((unsigned long *)at)[0]);
    for (i = 0; i < 0x180; i += 4) {              /* the relocated long */
        if (*(unsigned long *)(at + i) == at) {
            note(i);
        }
    }
    exec(3, "CHILD.X", (void *)at, (void *)(at + 0x40));
    note(regs[0]);
    CALL(0x49, LONG(at));

    mark(8);
    look("CHILD  ab cd");

    /* What cannot be started. */
    mark(9);
    exec(0, "NONE.X", "\0", 0);
    note(regs[0]);
    exec(0, "DATA", "\0", 0);
    note(regs[0]);
    exec(0, "A*.X", "\0", 0);
    note(regs[0]);
    exec(1, "\\NOWHERE\\CHILD.X", "\0", 0);
    note(regs[0]);
    walk();
    at = CALL(0x48, LONG((unsigned long)CALL(0x48, LONG(0xFFFFFF)) & 0xFFFFFF));
    exec(0, "CHILD.X", "\001N", 0);
    note(regs[0]);
    CALL(0x49, LONG(at));
    at = CALL(0x48, LONG(((unsigned long)CALL(0x48, LONG(0xFFFFFF)) & 0xFFFFFF) - 0x150));
    exec(0, "CHILD.X", "\001N", 0);
    note(regs[0]);
    CALL(0x49, LONG(at));
    /* Room for the image but a little: the size is the image's and the PSP's. */
    for (i = -8; i <= 8; i += 4) {
        at = CALL(0x48, LONG(((unsigned long)CALL(0x48, LONG(0xFFFFFF)) & 0xFFFFFF) - size - 0x100 - i));
        exec(0, "CHILD.X", "\001N", 0);
        note(regs[0]);
        CALL(0x49, LONG(at));
    }
    walk();

    /* Names without an extension, text with one, the path, and which of two. */
    mark(10);
    put("BAD.X", "this is no program, but it is longer than a header of one is, so", 64);
    exec(0, "BAD.X", "\0", 0);
    note(regs[0]);
    exec(0, "CHILD", "\001N", 0);
    note(regs[0]);
    put("CHILD.TXT", child_x, child_end - child_x);
    exec(0, "CHILD.TXT", "\001N", 0);
    note(regs[0]);
    exec(0, "SUB", "\001N", 0);
    note(regs[0]);
    CALL(0x41, LONG("CHILD.TXT"));
    look("BAD.X 1");
    look("NONE 1");
    look("NOWHERE\\CHILD 1");
    look("DATA");
    put("CHILD.R", child_x, 32);
    look("CHILD \tq");
    CALL(0x41, LONG("CHILD.X"));
    look("child");
    CALL(0x41, LONG("CHILD.R"));
    put("CHILD.X", child_x, child_end - child_x);
    CALL(0x3B, LONG("SUB"));
    look("CHILD 1");
    path = paths;
    look("CHILD 2");
    look("CHILD.X 3");
    look("NONE 3");
    exec(0, "CHILD.X", "\001N", paths);
    note(regs[0]);
    CALL(0x3B, LONG(".."));
    CALL(0x41, LONG("BAD.X"));

    run(11, 0, "CHILD.X", "\001G", 0);
    run(12, 0, "CHILD.X", "\001C", 0);

    CALL(0x3E, 5);
    note(CALL(0x41, LONG("DATA")));
    note(CALL(0x41, LONG("CHILD.X")));
    note(CALL(0x3A, LONG("SUB")));
    CALL(0x3B, LONG("\\"));
    note(CALL(0x3A, LONG("XNRE")));
    finish();
}
