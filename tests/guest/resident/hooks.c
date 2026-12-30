/* Calls of DOS that a program takes for itself (T-TSR-001, W6.2). PART 1: what
   a hook finds, and how it goes on; 2: a call that waits, CTRL+C and calls
   inside a hook; 3: the table itself, the ends of a process, _INDOSFLG and
   _SUPER_JSR. The same file runs on M0 (--bare --no-ask --no-history) and M3.
   No address is noted, only whether it is the one expected. */
#define MARKER (0x484F4F30 + PART) /* HOO1 on */
#define TABLE 6000
#include "go.h"

extern void hook(void), tick(void);
extern unsigned long found[16], frame[17], old, counted, inner[4];
extern unsigned short found_sr, way, later;
extern long iocs(long number, long d1, const void *a1);
__asm__(
    ".text\n.even\n"
    "hook:	movem.l %d0-%d7/%a0-%a7,found\n	move.w %sr,found_sr\n	addq.l #1,counted\n"
    "	movem.l %d0/%a0-%a1,-(%sp)\n	lea 12(%sp),%a0\n	lea frame,%a1\n	moveq #16,%d0\n"
    "1:	move.l (%a0)+,(%a1)+\n	dbra %d0,1b\n	movem.l (%sp)+,%d0/%a0-%a1\n"
    "	cmp.w #1,way\n	bcs.s jump\n	beq.s round\n	cmp.w #3,way\n	bcs.s own\n	beq.s more\n"
    /* 4: other values in the frame */
    "	move.l #0x31313131,12(%sp)\n	move.l #0x3A3A3A30,40(%sp)\n	move.w #0x1F,60(%sp)\n"
    "jump:	move.l old,-(%sp)\n	rts\n"
    /* 1: a call of the old routine, and something added to its answer */
    "round:	move.l old,-(%sp)\n	move.l #back,-(%sp)\n	move.l 4(%sp),-(%sp)\n	rts\n"
    "back:	addq.l #4,%sp\n	move.l %d0,inner\n	add.l #0x100,%d0\n	rts\n"
    /* 2: an answer of its own, with every register changed */
    "own:	movem.l marked,%d0-%d7/%a0-%a6\n	move.w #0x1F,%ccr\n	rts\n"
    /* 3: other calls first */
    "more:	movem.l %d0-%d7/%a0-%a6,-(%sp)\n	move.w #-1,-(%sp)\n	.short 0xFF33\n	move.l %d0,inner\n	.short 0xFF33\n	move.l %d0,inner+4\n"
    "	move.w #0x42,(%sp)\n	clr.w -(%sp)\n	.short 0xFF23\n	addq.l #4,%sp\n	.short 0xFF51\n	move.l %d0,inner+8\n"
    "	move.l 0x1C08.w,inner+12\n	movem.l (%sp)+,%d0-%d7/%a0-%a6\n	bra.s jump\n"
    /* a vertical interrupt that puts a key into the buffer, once */
    "tick:	movem.l %d0-%d2/%a0-%a2,-(%sp)\n	tst.w ticks\n	beq.s 3f\n	subq.w #1,ticks\n	bne.s 3f\n"
    "	move.l 0x814.w,%a0\n	addq.l #2,%a0\n	cmp.l #0x89A,%a0\n	bls.s 2f\n	lea 0x81C.w,%a0\n"
    "2:	move.w later,(%a0)\n	move.l %a0,0x814.w\n	addq.w #1,0x812.w\n"
    "3:	movem.l (%sp)+,%d0-%d2/%a0-%a2\n	rte\n"
    "iocs:	move.l 4(%sp),%d0\n	move.l 8(%sp),%d1\n	move.l 12(%sp),%a1\n	move.l %d2,-(%sp)\n	trap #15\n	move.l (%sp)+,%d2\n	rts\n"
    ".data\n.even\n.globl found,frame,old,counted,inner,found_sr,way,later,ticks\n"
    "marked:	.long 0x1020304,0x10101,0x20202,0x30303,0x40404,0x50505,0x60606,0x70707\n"
    "	.long 0x80800,0x90900,0xA0A00,0xB0B00,0xC0C00,0xD0D00,0xE0E00\n"
    "found:	.space 64\nframe:	.space 68\nold:	.long 0\ncounted: .long 0\ninner:	.space 16\n"
    "found_sr: .word 0\nway:	.word 0\nlater:	.word 0\nticks:	.word 0\n.text\n");
extern volatile unsigned short ticks;

static long psp;

static void push(unsigned short word)
{
    long s = CALL(0x20, LONG(0));
    unsigned long at = W32(0x814) + 2;

    if (at > 0x81C + 126) {
        at = 0x81C;
    }
    W16(at) = word;
    W32(0x814) = at;
    W16(0x812) = W16(0x812) + 1;
    CALL(0x20, LONG(s));
}

/* What the caller has back. */
static void result(int op)
{
    int i;

    note(which);
    /* With the cursor's place: _PUTCHAR and _PRINT. The memory differs too. */
    note(way != 2 && which == 0x99 && (op == 2 || op == 9) ? 0 : seen[0]);
    for (i = 1; i < 14; i++) {
        note(seen[i]);
    }
    note(seen[15] - ret_sp);
}

static void take(int op)
{
    old = CALL(0x25, 0xFF00 | op, LONG(hook));
    counted = 0;
}

static void give(int op)
{
    note(CALL(0x25, 0xFF00 | op, LONG(old)) == (long)hook);
}

/* One hooked call. */
static void one(int op, const unsigned short *words, int mode, int super)
{
    long s = 0;
    int i;

    note(0xCC000000 | mode << 16 | super << 12 | op);
    for (i = 0; i < 4; i++) {
        inner[i] = 0;
    }
    take(op);
    way = mode;
    if (super) {
        s = CALL(0x20, LONG(0));
    }
    go(0xFF00 | op, words);
    if (super) {
        CALL(0x20, LONG(s));
    }
    note(counted);
    give(op);
    for (i = 0; i < 8; i++) {
        note(found[i]);
    }
    note(found[8] == (unsigned long)hook);
    for (i = 9; i < 13; i++) {
        note(found[i]);
    }
    note(found[13] == (unsigned long)behind);
    note(found[14] - ret_sp);
    note(found_sr);
    for (i = 1; i < 14; i++) {
        note(frame[i]);
    }
    note(frame[14] - found[14]);
    note(frame[15] >> 16);
    note((frame[15] << 16 | frame[16] >> 16) == (unsigned long)behind);
    if (mode == 1) {
        note(op == 2 ? 0 : inner[0]);
    }
    if (mode == 3) {
        note(inner[0]);
        note(inner[1]);
        note(inner[2] - 16 - psp);
        note(inner[3] >> 8);
    }
    result(op);
}

#if PART == 1
static void part(void)
{
    static const char none[] = "NONE.TXT";
    unsigned long n = (unsigned long)none;
    unsigned short a[][7] = {{0x30}, {2, 0x41}, {0x19}, {0x3D, n >> 16, n, 0}, {0x0B}, {0x24, 2}, {0x06, 0x43}, {0x1D, 0x43, 1}};
    int mode, i;

    for (mode = 0; mode < 5; mode++) {
        for (i = 0; i < sizeof a / sizeof *a; i++) {
            one(a[i][0], a[i] + 1, mode, 0);
            if (mode != 4) {
                one(a[i][0], a[i] + 1, mode, 1);
            }
        }
    }
}
#elif PART == 2
static void part(void)
{
    static unsigned char line[12];
    unsigned long b = (unsigned long)line;
    unsigned short a[][7] = {{1}, {7}, {8}, {0x0A, b >> 16, b}, {0x1C, b >> 16, b, 0}, {0x3F, 0, b >> 16, b, 0, 4}};
    static const unsigned short keys[] = {0x1E61, 0x2C03};
    static const char kind[] = {0, 1, 3};
    int mode, i, k;

    CALL(0x25, 0xFFF1, LONG(onctrl));
    iocs(0x6C, 0, 0);
    note(iocs(0x6C, 1, tick));
    for (k = 0; k < 2; k++) {
        for (mode = 0; mode < 3; mode++) {
            for (i = 0; i < sizeof a / sizeof *a; i++) {
                line[0] = 1;
                if (i < 3 || k == 1) {
                    /* The key comes while the call waits. */
                    later = keys[k];
                    ticks = 9;
                } else {
                    push(keys[k]);
                    later = 0x1D0D;
                    ticks = 9;
                }
                one(a[i][0], a[i] + 1, kind[mode], 0);
                note(line[1]);
                note(CALL(0x0B, 0));
                note(CALL(0x0C, 0xFE));
            }
        }
    }
    iocs(0x6C, 0, 0);
}
#else
extern void jsr_in(void);
extern unsigned long sj[20], in_dos_at, in_dos[3];
extern void look(void);
__asm__(
    ".text\n.even\n"
    "jsr_in:	movem.l %d0-%d7/%a0-%a7,sj\n	move.w %sr,sj+64\n	move.w 4(%sp),sj+66\n	move.l 6(%sp),sj+68\n"
    "	move.l #0x77777777,%d0\n	move.l #0x88888888,%d1\n	move.l #0x99999999,%d7\n"
    "	move.l #0xAAAAAAA0,%a0\n	move.l #0xBBBBBBB0,%a5\n	move.w #0x1F,%ccr\n	rts\n"
    "look:	move.l %a0,-(%sp)\n	move.l in_dos_at,%a0\n	move.w (%a0),in_dos\n	move.b 2(%a0),in_dos+2\n"
    "	move.l (%sp)+,%a0\n	addq.l #1,counted\n	move.l old,-(%sp)\n	rts\n"
    ".data\n.even\n.globl sj,in_dos_at,in_dos\nsj:	.space 80\nin_dos_at: .long 0\nin_dos:	.space 12\n.text\n");

static unsigned long ends[6], from_start[6];

/* $FFF0 to $FFF2 in the table and in the PSP. */
static void read_ends(void)
{
    long s;
    int i;

    for (i = 0; i < 3; i++) {
        ends[i] = CALL(0x35, 0xFFF0 + i);
    }
    s = CALL(0x20, LONG(0));
    for (i = 0; i < 3; i++) {
        ends[3 + i] = W32(psp + 0x14 + i * 4);
    }
    CALL(0x20, LONG(s));
}

/* 1 for the value there was at the start, 2 for the program's own handler and 3
   for the one CTRL+C had at the start. */
static long kind(unsigned long at, unsigned long start)
{
    return at == start ? 1 : at == (unsigned long)onctrl ? 2 : at == from_start[1] ? 3 : at;
}

static void note_ends(void)
{
    int i;

    read_ends();
    for (i = 0; i < 6; i++) {
        note(kind(ends[i], from_start[i]));
    }
}

static void set(int low, unsigned long to)
{
    unsigned long was = CALL(0x25, 0xFF00 | low, LONG(to));

    note(kind(was, from_start[low - 0xF0]));
    note_ends();
}

static void child(const unsigned short *words, int bytes)
{
    static const char nothing[2];
    unsigned short a[7] = {0, (unsigned long)"C.R" >> 16, (unsigned long)"C.R", (unsigned long)nothing >> 16,
        (unsigned long)nothing, 0, 0};

    put("C.R", words, bytes);
    go(0xFF4B, a);
    note(which);
    note(seen[0]);
    note(CALL(0x4D, 0) & 0xFFFF);
    note(CALL(0x51, 0) - 16 - psp);
    note(seen[15] - ret_sp);
    note_ends();
}

static void part(void)
{
    static const unsigned short leave[] = {0xFF00}, code7[] = {0x3F3C, 7, 0xFF4C}, broken[] = {0xFFF1}, given_up[] = {0xFFF2};
    /* sets $FFF1, $FFF2 and $FF19, and goes */
    static const unsigned short sets[] = {0x4879, 0x0011, 0x1110, 0x3F3C, 0xFFF1, 0xFF25, 0x4879, 0x0022, 0x2220, 0x3F3C,
        0xFFF2, 0xFF25, 0x4879, 0x0033, 0x3330, 0x3F3C, 0xFF19, 0xFF25, 0x3F3C, 9, 0xFF4C};
    static const unsigned short *const kids[] = {leave, code7, broken, given_up, sets};
    static const char sizes[] = {2, 6, 2, 2, 42}, ops[] = {0x00, 0x4C, 0x4B, 0x3C, 0x30};
    static unsigned short w[7];
    long s, was;
    int i, j;

    read_ends();
    for (i = 0; i < 6; i++) {
        from_start[i] = ends[i];
    }
    note(0xAA01);
    set(0xF2, 0x222220);
    set(0xF1, 0x111110);
    set(0xF2, 0x222230);
    set(0xF0, 0x101010);
    set(0xF1, 0x111120);
    set(0xF0, from_start[0]);
    set(0xF1, from_start[1]);
    set(0xF2, from_start[2]);
    /* The program's own handler gets the end of a child. */
    note(0xAA02);
    set(0xF1, (unsigned long)onctrl);
    set(0xF1, from_start[1]);
    set(0xF2, from_start[2]);
    note(0xAA03);
    was = CALL(0x35, 0xFF19);
    for (i = 0; i < 5; i++) {
        child(kids[i], sizes[i]);
    }
    note(CALL(0x35, 0xFF19));
    CALL(0x25, 0xFF19, LONG(was));
    /* The same children while calls are taken. */
    note(0xAA04);
    way = 0;
    for (j = 0; j < 5; j++) {
        for (i = 0; i < 4; i++) {
            take(ops[j]);
            child(kids[i], sizes[i]);
            note(counted);
            give(ops[j]);
            s = CALL(0x20, LONG(0));
            note(W16(0x1C08));
            CALL(0x20, LONG(s));
        }
    }
    /* A write into the table is as good as _INTVCS. */
    note(0xAA05);
    old = CALL(0x35, 0xFF30);
    counted = 0;
    s = CALL(0x20, LONG(0));
    note(W32(0x1800 + 0x30 * 4) == old);
    W32(0x1800 + 0x30 * 4) = (unsigned long)hook;
    CALL(0x20, LONG(s));
    note(CALL(0x35, 0xFF30) == (long)hook);
    note(CALL(0x30, 0));
    note(counted);
    give(0x30);
    /* The two numbers of one call are two entries. */
    old = CALL(0x35, 0xFF81);
    note(old == CALL(0x35, 0xFF51));
    take(0x51);
    note(CALL(0x81, 0) == CALL(0x51, 0));
    note(counted);
    give(0x51);
    take(0x81);
    note(CALL(0x81, 0) == CALL(0x51, 0));
    note(counted);
    give(0x81);
    /* A number that no version has. */
    take(0xD0);
    way = 2;
    note(CALL(0xD0, 0));
    note(counted);
    way = 0;
    give(0xD0);
    /* The flag that tells of a call under way. */
    note(0xAA06);
    in_dos_at = CALL(0xF5, 0);
    note(in_dos_at);
    for (i = 0; i < 3; i++) {
        static const unsigned char which_call[] = {0x30, 0x19, 0x4D};

        old = CALL(0x25, 0xFF00 | which_call[i], LONG(look));
        in_dos[0] = 0;
        CALL(which_call[i], 0);
        note(in_dos[0]);
        CALL(0x25, 0xFF00 | which_call[i], LONG(old));
        s = CALL(0x20, LONG(0));
        note(W16(in_dos_at));
        CALL(0x20, LONG(s));
    }
    /* A routine called in supervisor mode. */
    note(0xAA07);
    w[0] = (unsigned long)jsr_in >> 16;
    w[1] = (unsigned long)jsr_in;
    for (i = 0; i < 2; i++) {
        s = i ? CALL(0x20, LONG(0)) : 0;
        go(0xFFF6, w);
        if (i) {
            CALL(0x20, LONG(s));
        }
        for (j = 0; j < 14; j++) {
            note(sj[j]);
        }
        /* The bits of the flags are those of the code before. */
        note(sj[16] & 0xFF00FF00);
        note(sj[17] == (unsigned long)behind);
        note(i ? ret_sp - sj[15] : 0);
        result(0xF6);
    }
}
#endif

int main(void)
{
    begin();
    psp = CALL(0x51, 0) - 16;
    CALL(0x1F, 0);
    part();
    CALL(0x20, 0, 0);
    finish();
}
