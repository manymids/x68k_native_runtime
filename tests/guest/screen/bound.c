/* Files with several programs in one, as BIND makes them: _EXEC with the
   number of a program in the high byte of its mode. The same file runs on M0
   and on M3. $FE4 holds the address of the table, $FE8 its length, and $FE0
   gets `BOUN`. */
#define MARKER 0x424F554E
#define TABLE 9000
#define main exec_main
#include "../exec/exec.c"
#undef main

static unsigned char file[8000];
static long part;

static void set32(unsigned char *at, unsigned long value)
{
    at[0] = value >> 24;
    at[1] = value >> 16;
    at[2] = value >> 8;
    at[3] = value;
}

/* The names in the list: those of the tests, and two for what a name finds. */
static const char *const lists[3][4] = {
    {"BOUND   X  ", "module1 x  ", "MODULE2 X  ", "MODULE3 X  "},
    {"SAME    X  ", "SAME    XY ", "SAME    X  ", "SAME    R  "},
    {"OTHER   XYZ", "MODULE1 AXY", "module2 XY ", "MODULE2 R  "}};
static const char *const *names = lists[0];

/* Four programs and their list. They differ in the size of their BSS, in
   being for the top of memory, and the last is no program. */
static long build(int programs)
{
    long size = child_end - child_x, at, i, k;

    size = (size + 1) & ~1;
    part = size;
    for (i = 0; i < 8000; i++) file[i] = 0;
    for (k = 0; k < programs; k++) {
        for (i = 0; i < child_end - child_x; i++) file[k * size + i] = child_x[i];
        set32(file + k * size + 0x14, 0x30 + k * 0x100);
    }
    if (programs > 2) file[2 * size + 3] = 2;
    if (programs > 3) file[3 * size] = 'Z';
    at = programs * size;
    set32(file + 0x3C, at);
    for (k = 0; k < programs; k++) {
        unsigned char *entry = file + at + k * 32;

        for (i = 0; i < 11; i++) entry[i] = names[k][i];
        entry[11] = 0x20;
        entry[23] = 0x12;
        set32(entry + 28, k * size);
    }
    return at + programs * 32;
}

static void start(int step, int mode, const char *name)
{
    run(step, mode, name, "\001N", 0);
    if (mailbox[1] != 0x55555555) seen();
}

static void place_at(int mode, const char *name, long room)
{
    long at = CALL(0x48, LONG(0x800)), i;

    child = 0;
    for (i = 0; i < 0x200; i++) ((long *)at)[i] = 0x66666666;
    exec(mode, name, (void *)at, (void *)(at + room));
    note(mode);
    note(regs[0]);
    note(((long *)at)[0]);
    CALL(0x49, LONG(at));
}

int main(void)
{
    static const int modes[] = {0x000, 0x100, 0x200, 0x300, 0x400, 0x500, 0x7F00, 0xFF00, 0x8000};
    static const char *const wanted[] = {
        "BOUND.X", "MODULE1.X", "MODULE2.X", "module2.x", "NONE.X", "MODULE1", "MODULE2.R", "MODULE2.Q", "MODULE1.",
        "MODULE1.XX", "MODULE1.X1", "MODULE1.ABCD", "MODULE1..X", "MODULE1 .X", "MODULE1.X ", "A:MODULE1.X", "\\MODULE1.X",
        "SAME.X", "SAME.R", "SAME", "SAME.XY", "SAME.QY", "SAME.X?", "SAME.*", "?AME.Q", "S*.X", "*", "*.*", "*.X", "B*.X",
        "OTHER.XYZ", "OTHER.AYZ", "OTHER.XYA", "OTHER.XY", "OTHER", "MODULE1.AXY", "MODULE2.XY", "MODULE2.xy", "MODULE?.X",
        "module?.?Y", "MODULE", "MODULE12.X", ""};
    unsigned short four[3];
    long size, entry, h;
    int i, k;

    setup();
    parent = ((unsigned long *)me)[1];
    put("BOUND.X", file, build(4));
    for (i = 0; i < 9; i++) start(0x10 + i, modes[i], "BOUND.X");
    for (i = 0; i < 4; i++) start(0x20 + i, modes[i], "CHILD.X");
    mark(0x30);
    for (i = 0; i < 6; i++) place_at(3 + modes[i], "BOUND.X", 0x800);
    place_at(0x103, "BOUND.X", 0x240);
    place_at(0x103, "CHILD.X", 0x800);
    /* Load, then run. */
    mark(0x31);
    exec(0x101, "BOUND.X", "\001N", 0);
    entry = regs[0];
    child = entry - 0x100;
    mark(0x32);
    note(place(regs[0]));
    for (i = 8; i < 13; i++) note(place(regs[i]));
    walk();
    four[0] = 4;
    four[1] = (unsigned long)entry >> 16;
    four[2] = entry;
    for (i = 0; i < 100; i++) mailbox[i] = 0x55555555;
    exec_call(four, 6);
    after(0x33);
    seen();

    /* Lists that are not right. */
    size = build(2);
    set32(file + 0x3C, size + 0x1000);
    put("BADLIST.X", file, size);
    start(0x40, 0, "BADLIST.X");
    start(0x41, 0x100, "BADLIST.X");
    build(2);
    set32(file + 2 * part + 32 + 28, 0x7000);
    put("BADPLACE.X", file, size);
    start(0x42, 0x100, "BADPLACE.X");
    build(2);
    put("ONE.X", file, size - 8);
    start(0x43, 0x100, "ONE.X");
    start(0x44, 0x100, "DATA");
    start(0x45, 0x100, "NONE.X");

    /* Mode 5 gives the number of a name. */
    mark(0x50);
    for (k = 0; k < 3; k++) {
        names = lists[k];
        put("BOUND.X", file, build(4));
        for (i = 0; i < sizeof(wanted) / sizeof(*wanted); i++) {
            exec(5, "BOUND.X", wanted[i], 0);
            note(regs[0]);
        }
    }
    for (i = 0; i < 6; i++) {
        exec(5, "CHILD.X", wanted[i], 0);
        note(regs[0]);
    }
    CALL(0x3E, 5);
    CALL(0x41, LONG("DATA"));
    CALL(0x41, LONG("CHILD.X"));
    CALL(0x41, LONG("BOUND.X"));
    CALL(0x41, LONG("BADLIST.X"));
    CALL(0x41, LONG("BADPLACE.X"));
    CALL(0x41, LONG("ONE.X"));
    CALL(0x3A, LONG("SUB"));
    CALL(0x3B, LONG("\\"));
    h = CALL(0x3A, LONG("XNRE"));
    note(h);
    finish();
}
