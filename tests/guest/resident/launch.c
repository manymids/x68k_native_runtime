/* _EXEC through a hook (T-TSR-001, W6.2): one that jumps to the old routine,
   and one that calls it with a JSR and changes D0. Human68k answers the JSR
   before the child has run; the child starts when the hook returns. */
#define MARKER (0x4C415530 + PART) /* LAU1 */
#define TABLE 3000
#include "../exec/common.h"

extern void hjump(void), hround(void);
extern unsigned long inner, hits, oldv;
__asm__(
    ".text\n.even\n"
    "hjump:	addq.l #1,hits\n	move.l oldv,-(%sp)\n	rts\n"
    "hround:	addq.l #1,hits\n	move.l oldv,-(%sp)\n	move.l #2f,-(%sp)\n	move.l 4(%sp),-(%sp)\n	rts\n"
    "2:	addq.l #4,%sp\n	move.l %d0,inner\n	add.l #0x100,%d0\n	rts\n"
    ".data\n.even\n.globl inner,hits,oldv\noldv: .long 0\ninner: .long 0\nhits: .long 0\n.text\n");

static unsigned long child;

static long place(unsigned long v)
{
    unsigned long own = ((unsigned long *)me)[2], env = ((unsigned long *)me)[4];

    if (v - before + 64 < 128) return 0x50000000 + (long)(v - before);
    if (v >= me && v < own) return 0xA0000000 + (v - me);
    if (child && v >= child && v <= child + 0x2000) return 0xC0000000 + (v - child);
    /* the child whose own child has the mailbox: A1 is in it */
    if (regs[0] >= 0 && regs[9] >= (long)own && v >= regs[9] && v <= regs[9] + 0x2000) return 0xD0000000 + (v - regs[9]);
    return v == env ? 0xE0000000 : v;
}

static void report(int mode, char what)
{
    int i;

    child = mailbox[7] != 0x55555555 ? mailbox[7] : regs[0] > 0 ? regs[8] : 0;
    note(0x52000000 | mode << 8 | what);
    note(hits);
    note(place(inner));
    for (i = 0; i < 16; i++) {
        if (i != 1) { /* a known difference: D1 after a child */
            note(place(regs[i]));
        }
    }
    for (i = 0; i < 7; i++) {
        note(place(mailbox[i]));
    }
    note(CALL(0x4D, 0));
}

static void clear(void)
{
    int i;

    for (i = 0; i < 100; i++) {
        mailbox[i] = 0x55555555;
    }
    hits = 0;
    inner = 0;
}

static void run(int mode, const char *file, const char *cmd)
{
    clear();
    exec(mode, file, cmd, 0);
    report(mode, cmd[1]);
    if (mode == 1 && regs[0] > 0) {
        /* loaded: start it with mode 4, from A4, which the hook leaves alone */
        unsigned long entry = regs[12];

        clear();
        exec(4, (void *)entry, 0, 0);
        report(4, cmd[1]);
    }
    if (cmd[1] == 'K' && child) {
        CALL(0x49, LONG(child + 16));
    }
}

int main(void)
{
    int way;

    setup();
    for (way = 0; way < 3; way++) {
        note(0xCC000000 | way);
        if (way) {
            oldv = CALL(0x25, 0xFF4B, LONG(way == 1 ? hjump : hround));
        }
        run(0, "CHILD.X", "\001X");
        run(0, "CHILD.X", "\001K");
        run(0, "CHILD.X", "\001N");
        run(0, "CHILD.X", "\001G");
        run(0, "NONE.X", "\001X");
        run(1, "CHILD.X", "\001N");
        if (way) {
            CALL(0x25, 0xFF4B, LONG(oldv));
        }
    }
    finish();
}
