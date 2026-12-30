/* A program that stays after its end (T-TSR-001): it takes a call of DOS, a
   trap, a routine of IOCS and an interrupt, keeps its memory, is called back,
   and is taken out again. PART 1: taken out by its parent, 2: by another
   program, 3: started by a program that has ended since. The same file runs on
   M0 (--bare --no-ask --no-history) and on M3. Addresses are noted from the
   first block of the program that stays. */
#define MARKER (0x52455330 + PART) /* RES1 on */
#define TABLE 3000
#include "go.h"

extern unsigned char res[], res_end[];
/* The program, in a file without a header (.R): it runs wherever it is. The
   first letter of its command line says what to do: S stay, D take the one that
   stayed out, N start another with S and end. */
__asm__(
    ".text\n.even\n.globl res,res_end\n"
    "res:	move.b 1(%a2),%d2\n	lea 0x3000(%a0),%sp\n"
    "	cmp.b #'D',%d2\n	beq.w r_out\n	cmp.b #'N',%d2\n	beq.w r_next\n"
    "	lea r_psp(%pc),%a5\n	move.l %a0,(%a5)\n"
    "	move.l #0x3000-16,-(%sp)\n	pea 16(%a0)\n	.short 0xFF4A\n	addq.l #8,%sp\n" /* _SETBLOCK */
    "	pea 0x234.w\n	.short 0xFF48\n	addq.l #4,%sp\n	lea r_block(%pc),%a5\n	move.l %d0,(%a5)\n" /* _MALLOC */
    "	clr.w -(%sp)\n	pea r_data(%pc)\n	.short 0xFF3D\n	addq.l #6,%sp\n	lea r_handle(%pc),%a5\n	move.l %d0,(%a5)\n"
    "	pea r_dos(%pc)\n	move.w #0xFF30,-(%sp)\n	.short 0xFF25\n	addq.l #6,%sp\n	lea r_old_dos(%pc),%a5\n	move.l %d0,(%a5)\n"
    "	pea r_trap(%pc)\n	move.w #0x23,-(%sp)\n	.short 0xFF25\n	addq.l #6,%sp\n	lea r_old_trap(%pc),%a5\n	move.l %d0,(%a5)\n"
    "	pea r_iocs(%pc)\n	move.w #0x17F,-(%sp)\n	.short 0xFF25\n	addq.l #6,%sp\n	lea r_old_iocs(%pc),%a5\n	move.l %d0,(%a5)\n"
    "	pea 0x4321.w\n	move.w #0xFFF1,-(%sp)\n	.short 0xFF25\n	addq.l #6,%sp\n"
    "	lea r_tick(%pc),%a1\n	moveq #0x6C,%d0\n	move.w #1,%d1\n	trap #15\n	lea r_took(%pc),%a5\n	move.l %d0,(%a5)\n"
    "	move.w #0x1203,-(%sp)\n	move.l #r_kept-res,-(%sp)\n	.short 0xFF31\n"
    /* D */
    "r_out:	move.w #0xFF30,-(%sp)\n	.short 0xFF35\n	addq.l #2,%sp\n	move.l %d0,%a4\n"
    "	cmp.l #0x584E5252,-(%a4)\n	bne.w r_not\n	lea res-r_mark(%a4),%a4\n"
    "	moveq #0x6C,%d0\n	suba.l %a1,%a1\n	trap #15\n"
    "	move.l r_old_dos-res(%a4),-(%sp)\n	move.w #0xFF30,-(%sp)\n	.short 0xFF25\n	addq.l #6,%sp\n"
    "	move.l r_old_trap-res(%a4),-(%sp)\n	move.w #0x23,-(%sp)\n	.short 0xFF25\n	addq.l #6,%sp\n"
    "	move.l r_old_iocs-res(%a4),-(%sp)\n	move.w #0x17F,-(%sp)\n	.short 0xFF25\n	addq.l #6,%sp\n"
    "	move.l r_block-res(%a4),-(%sp)\n	.short 0xFF49\n	move.l %d0,%d7\n	addq.l #4,%sp\n"
    "	move.l r_psp-res(%a4),%a0\n	pea 16(%a0)\n	.short 0xFF49\n	addq.l #4,%sp\n	or.l %d7,%d0\n"
    "	bne.s r_not\n	move.w #0x55,-(%sp)\n	.short 0xFF4C\n"
    "r_not:	move.w #0x66,-(%sp)\n	.short 0xFF4C\n"
    /* N */
    "r_next:	move.l #0x3000-16,-(%sp)\n	pea 16(%a0)\n	.short 0xFF4A\n	addq.l #8,%sp\n"
    "	clr.l -(%sp)\n	pea r_stay(%pc)\n	pea r_name(%pc)\n	clr.w -(%sp)\n	.short 0xFF4B\n	lea 14(%sp),%sp\n"
    "	move.w %d0,-(%sp)\n	.short 0xFF4C\n"
    "r_stay:	.byte 1,'S',0\nr_name:	.asciz \"RES.R\"\nr_data:	.asciz \"DATA\"\n	.even\n"
    /* What stays. */
    "r_mark:	.long 0x584E5252\n"
    "r_dos:	lea r_dos_n(%pc),%a0\n	addq.l #1,(%a0)\n	move.l r_old_dos(%pc),-(%sp)\n	rts\n"
    /* TRAP #3: D0 to the routine at A0, and what is counted to A1 */
    "r_trap:	movem.l %d1/%a2,-(%sp)\n	jsr (%a0)\n	lea r_dos_n(%pc),%a2\n	move.l (%a2)+,(%a1)+\n	move.l (%a2)+,(%a1)+\n"
    "	move.l (%a2)+,(%a1)+\n	addq.l #1,(%a2)\n	movem.l (%sp)+,%d1/%a2\n	rte\n"
    "r_iocs:	move.l %a0,-(%sp)\n	lea r_iocs_n(%pc),%a0\n	addq.l #1,(%a0)\n	move.l (%sp)+,%a0\n	move.l r_old_iocs(%pc),-(%sp)\n	rts\n"
    "r_tick:	move.l %a0,-(%sp)\n	lea r_tick_n(%pc),%a0\n	addq.l #1,(%a0)\n	move.l (%sp)+,%a0\n	rte\n"
    "	.globl r_psp,r_kept,r_dos,r_dos_n\n"
    "r_dos_n:	.long 0\nr_iocs_n: .long 0\nr_tick_n: .long 0\n	.long 0\n"
    "r_psp:	.long 0\nr_block: .long 0\nr_handle: .long 0\nr_took:	.long 0\n"
    "r_old_dos: .long 0\nr_old_trap: .long 0\nr_old_iocs: .long 0\n"
    "r_kept:	.space 64\nres_end:	.even\n");
extern unsigned char r_psp[], r_kept[], r_dos[], r_dos_n[];

static unsigned long resident; /* its block */
static unsigned long base;
static volatile long called;

static long callback(void)
{
    register long given asm("d0");
    long value = given;

    called++;
    return value * 3;
}

static long ask(long value, unsigned long *counts)
{
    register long d0 asm("d0") = value;
    register void *a0 asm("a0") = callback;
    register unsigned long *a1 asm("a1") = counts;

    asm volatile("trap #3" : "+d"(d0), "+a"(a0), "+a"(a1) : : "d1", "d2", "cc", "memory");
    return d0;
}

static long iocs(long number, long d1, long d2)
{
    register long d0 asm("d0") = number;
    register long r1 asm("d1") = d1;
    register long r2 asm("d2") = d2;

    register long a1 asm("a1") = 0;

    asm volatile("trap #15" : "+d"(d0), "+d"(r1), "+d"(r2), "+a"(a1) : : "a0", "cc", "memory");
    return d0;
}

static long run(const char *what)
{
    static unsigned char line[8];
    unsigned short a[7] = {0, (unsigned long)"RES.R" >> 16, (unsigned long)"RES.R", (unsigned long)line >> 16,
        (unsigned long)line, 0, 0};

    line[0] = 1;
    line[1] = what[0];
    /* No register comes back but the stack. */
    go(0xFF4B, a);
    return seen[0];
}

/* The blocks from this program on: where, whose, and how long. */
static void blocks(void)
{
    long s = CALL(0x20, LONG(0));
    unsigned long at, next, owner;
    int count = 0;

    for (at = me; at && count < 12; at = next, count++) {
        next = W32(at + 12);
        owner = W32(at + 4);
        if (at != me) {
            note(at - base);
        }
        note(owner == me ? 1 : owner >> 24 ? owner - base : owner == base ? 2 : owner < me ? 3 : 4);
        note(W32(at + 8) - (at == me ? me : at));
    }
    CALL(0x20, LONG(s));
    note(0xBB000000 | count);
}

static void state(void)
{
    static unsigned char buffer[4];
    long s;

    blocks();
    note(CALL(0x48, 0xFFFF, 0xFFFF) >> 24);
    note(CALL(0x51, 0) - 16 == me);
    /* The next free handle, and its file. */
    note(s = CALL(0x3D, LONG("DATA"), 0));
    CALL(0x3E, s);
    note(CALL(0x3F, 6, LONG(buffer), LONG(4)));
    s = CALL(0x35, 0xFFF1);
    note(s != 0x4321);
}

/* What the one that stays does when it is called. */
static void use(void)
{
    static unsigned long counts[3], later[3];
    volatile long wait;
    long i;

    for (i = 0; i < 3; i++) {
        note(CALL(0x30, 0));
        note(iocs(0x7F, 0, 0) >= 0);
    }
    called = 0;
    note(ask(0x1234, counts));
    note(called);
    note(counts[0]);
    note(counts[1]);
    /* The interrupt goes on. */
    for (wait = 0; wait < 40000; wait++) {
    }
    note(ask(-7, later));
    note(later[0]);
    note(later[1]);
    note(later[2] > counts[2]);
}

#define AT(symbol) (resident + 0x100 + ((unsigned long)(symbol) - (unsigned long)res))
#define KEPT(symbol) W32(AT(symbol))

/* Take it out as its parent, from what stands behind its handler. */
static void out(void)
{
    long s;
    unsigned long f[7], i;

    s = CALL(0x20, LONG(0));
    for (i = 0; i < 7; i++) {
        f[i] = W32(AT(r_psp) + i * 4);
    }
    CALL(0x20, LONG(s));
    note(f[0] == resident);
    note(f[1] - base);
    note(f[2]);
    note(f[3]);
    iocs(0x6C, 0, 0);
    note(CALL(0x25, 0xFF30, LONG(f[4])) == AT(r_dos));
    CALL(0x25, 0x23, LONG(f[5]));
    CALL(0x25, 0x17F, LONG(f[6]));
    note(CALL(0x49, LONG(f[1])));
    note(CALL(0x49, LONG(f[1])));
    blocks();
    note(CALL(0x49, LONG(f[0] + 16)));
    note(CALL(0x49, LONG(f[0] + 16)));
}

int main(void)
{
    unsigned long free, dos30, other;
    int round;

    begin();
    me = CALL(0x51, 0) - 16;
    CALL(0x0E, 2);
    CALL(0x39, LONG("\\XNRT"));
    CALL(0x3B, LONG("\\XNRT"));
    put("RES.R", res, res_end - res);
    put("DATA", "0123456789", 10);
    dos30 = CALL(0x35, 0xFF30);
    free = CALL(0x48, 0xFFFF, 0xFFFF);
    for (round = 0; round < 3; round++) {
        note(0xAA00 + round);
#if PART == 3
        note(run("N"));
#else
        note(run("S"));
#endif
        note(CALL(0x4D, 0));
        /* The handler tells where it is. */
        resident = CALL(0x35, 0xFF30) - ((unsigned long)r_dos - (unsigned long)res) - 0x100;
        base = resident;
        state();
        use();
        /* Memory for others, while it stays. */
        other = CALL(0x48, 0, 0x4000);
        note(other > resident);
        blocks();
        CALL(0x49, LONG(other));
        use();
        /* A program that comes and goes leaves it alone. */
        if (round == 1) {
            CALL(0x49, LONG(resident + 0x10 + 1));
            blocks();
        }
#if PART == 1
        out();
#else
        note(run("D"));
#endif
        state();
        note(CALL(0x35, 0xFF30) == dos30);
        note(CALL(0x48, 0xFFFF, 0xFFFF) == free);
        /* Nobody is there to be taken out. */
        note(run("D"));
    }
    CALL(0x20, 0, 0);
    finish();
}
