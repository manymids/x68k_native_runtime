/* CTRL+C in a call below hooks that wait for it with a JSR, on stacks of their
   own and inside each other: the program that made the first call goes on, with
   its registers (T-TSR-001, W6.2). */
#define MARKER (0x4F555430 + PART) /* OUT1 on */
#define TABLE 2000
#include "go.h"

extern void hb(void), ha(void), hj(void), tick(void);
extern unsigned long oldb, olda, cnt_a, cnt_b, after_b;
extern unsigned short own_b, own_a;
extern volatile unsigned short ticks;
__asm__(
    ".text\n.even\n"
    /* on _GETC: a JSR, on the same stack or on one of its own */
    "hb:	addq.l #1,cnt_b\n	tst.w own_b\n	bne.s 1f\n"
    "	move.l oldb,-(%sp)\n	move.l #2f,-(%sp)\n	move.l 4(%sp),-(%sp)\n	rts\n"
    "2:	addq.l #4,%sp\n	addq.l #1,after_b\n	rts\n"
    "1:	move.l %sp,bsave\n	lea bstack_end,%sp\n	move.l oldb,%a0\n	jsr (%a0)\n"
    "	move.l bsave,%sp\n	addq.l #1,after_b\n	rts\n"
    /* on _GETC: a jump */
    "hj:	addq.l #1,cnt_b\n	move.l oldb,-(%sp)\n	rts\n"
    /* on _PRINT: calls _GETC itself */
    "ha:	addq.l #1,cnt_a\n	tst.w own_a\n	bne.s 1f\n	.short 0xFF01\n	rts\n"
    "1:	move.l %sp,asave\n	lea astack_end,%sp\n	.short 0xFF01\n	move.l asave,%sp\n	rts\n"
    "tick:	movem.l %d0-%d2/%a0-%a2,-(%sp)\n	tst.w ticks\n	beq.s 3f\n	subq.w #1,ticks\n	bne.s 3f\n"
    "	move.l 0x814.w,%a0\n	addq.l #2,%a0\n	cmp.l #0x89A,%a0\n	bls.s 2f\n	lea 0x81C.w,%a0\n"
    "2:	move.w #0x2E03,(%a0)\n	move.l %a0,0x814.w\n	addq.w #1,0x812.w\n"
    "3:	movem.l (%sp)+,%d0-%d2/%a0-%a2\n	rte\n"
    ".data\n.even\n.globl oldb,olda,cnt_a,cnt_b,after_b,own_b,own_a,ticks\n"
    "oldb: .long 0\nolda: .long 0\ncnt_a: .long 0\ncnt_b: .long 0\nafter_b: .long 0\n"
    "own_b: .word 0\nown_a: .word 0\nticks: .word 0\nbsave: .long 0\nasave: .long 0\n"
    ".bss\n.even\n.space 0x800\nbstack_end: .space 16\n.space 0x800\nastack_end: .space 16\n.text\n");

static long iocs(long number, long d1, const void *a1)
{
    register long d0 asm("d0") = number;
    register long r1 asm("d1") = d1;
    register const void *ra1 asm("a1") = a1;

    asm volatile("trap #15" : "+d"(d0), "+d"(r1), "+a"(ra1) : : "d2", "a0", "cc", "memory");
    return d0;
}

static const char text[] = "x";

/* How _GETC and _PRINT are hooked. */
static const struct {
    unsigned char print, get, own_a, own_b;
} ways[] = {{0, 0, 0, 0}, {0, 1, 0, 0}, {0, 1, 0, 1}, {0, 2, 0, 0}, {1, 0, 0, 0}, {1, 0, 1, 0},
            {1, 1, 0, 0}, {1, 1, 1, 0}, {1, 1, 0, 1}, {1, 1, 1, 1}, {1, 2, 0, 0}, {1, 2, 1, 0}};

int main(void)
{
    unsigned long p = (unsigned long)text;
    unsigned short getc_w[7] = {0}, print_w[7] = {p >> 16, p};
    long s, i, way;

    begin();
    CALL(0x25, 0xFFF1, LONG(onctrl));
    iocs(0x6C, 0, 0);
    iocs(0x6C, 1, tick);
    for (way = 0; way < sizeof ways / sizeof *ways; way++) {
        note(0xCC000000 | way);
        own_a = ways[way].own_a;
        own_b = ways[way].own_b;
        cnt_a = cnt_b = after_b = 0;
        if (ways[way].get) {
            oldb = CALL(0x25, 0xFF01, LONG(ways[way].get == 1 ? hb : hj));
        }
        if (ways[way].print) {
            olda = CALL(0x25, 0xFF09, LONG(ha));
        }
        ticks = 10;
        go(ways[way].print ? 0xFF09 : 0xFF01, ways[way].print ? print_w : getc_w);
        note(which);
        note(sr_seen & 0xFF00);
        for (i = 0; i < 14; i++) {
            note(seen[i]);
        }
        note(seen[15] - ret_sp);
        note(cnt_a);
        note(cnt_b);
        note(after_b);
        s = CALL(0x20, LONG(0));
        note(W16(0x1C08));
        CALL(0x20, LONG(s));
        if (ways[way].get) {
            CALL(0x25, 0xFF01, LONG(oldb));
        }
        if (ways[way].print) {
            CALL(0x25, 0xFF09, LONG(olda));
        }
        CALL(0x0C, 0xFE);
    }
    iocs(0x6C, 0, 0);
    finish();
}
