/* Which kind of program a file is taken for: by its extension, and by the
   top byte of the address of its name. BASIC loads its functions, X files
   called .FNC, by naming the kind. The same file runs on M0 and on M3. $FE4
   holds the address of the table, $FE8 its length, and $FE0 gets `KIND`. */
#define MARKER 0x4B494E44
#define TABLE 9000
#define main exec_main
#include "../exec/exec.c"
#undef main

static const char *const names[] = {"FILE.X", "FILE.R", "FILE.Z", "FILE.FNC", "FILE", "FILE.XX", "FILE.x"};
/* moveq #kind,d0 / move.w d0,-(sp) / _EXIT2 */
static const unsigned char raw[] = {0x70, 0x2A, 0x3F, 0x00, 0xFF, 0x4C, 0, 0};

static const char *named(const char *name, long kind)
{
    return (const char *)((unsigned long)name | kind << 24);
}

static void place_at(const char *name, long room)
{
    long at = CALL(0x48, LONG(0x800)), i;

    child = 0;
    for (i = 0; i < 0x200; i++) ((long *)at)[i] = 0x66666666;
    exec(3, name, (void *)at, (void *)(at + room));
    note(regs[0]);
    note(((long *)at)[0]);
    note(((long *)at)[1]);
    CALL(0x49, LONG(at));
}

int main(void)
{
    static const unsigned char kinds[] = {0, 1, 2, 3, 4, 5, 0x20, 0x80, 0x83, 0xFF};
    int i, k;

    setup();
    parent = ((unsigned long *)me)[1];
    for (i = 0; i < 7; i++) {
        put(names[i], child_x, child_end - child_x);
        mark(0x100 + i);
        for (k = 0; k < 10; k++) {
            note(kinds[k]);
            place_at(named(names[i], kinds[k]), 0x800);
        }
        put(names[i], raw, 8);
        mark(0x200 + i);
        for (k = 0; k < 10; k++) {
            note(kinds[k]);
            place_at(named(names[i], kinds[k]), 0x800);
        }
        CALL(0x41, LONG(names[i]));
    }
    /* Run them, where what is in the file fits the kind. */
    for (i = 3; i < 5; i++) {
        put(names[i], child_x, child_end - child_x);
        mark(0x300 + i);
        for (k = 0; k < 100; k++) mailbox[k] = 0x55555555;
        exec(0, named(names[i], 3), "\001N", 0);
        note(regs[0]);
        note(mailbox[1] != 0x55555555);
        put(names[i], raw, 8);
        mark(0x400 + i);
        exec(0, named(names[i], 1), "\001N", 0);
        note(regs[0]);
        exec(0, names[i], "\001N", 0);
        note(regs[0]);
        CALL(0x41, LONG(names[i]));
    }
    CALL(0x3E, 5);
    CALL(0x41, LONG("DATA"));
    CALL(0x41, LONG("CHILD.X"));
    CALL(0x3A, LONG("SUB"));
    CALL(0x3B, LONG("\\"));
    CALL(0x3A, LONG("XNRE"));
    finish();
}
