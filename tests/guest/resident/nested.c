/* Keys that a routine of TRAP #11 to #13 presses itself, calls that it makes,
   and a routine that does not come back (T-TSR-001, W6.2). */
#define MARKER (0x4E455330 + PART) /* NES1 */
#define TABLE 1500
#include "go.h"

extern void trap11(void), trap12(void), trap13(void), press(long);
extern unsigned long hits[200];
extern volatile unsigned short hit_count, depth, trig, away;
extern unsigned char inner[2][8];
__asm__(
    ".text\n.even\n"
    "trap11:	move.w #11,number\n	bra.s 1f\ntrap12:	move.w #12,number\n	bra.s 1f\ntrap13:	move.w #13,number\n"
    "1:	movem.l %d0-%d2/%a0-%a2,-(%sp)\n	move.w hit_count,%d1\n	cmp.w #40,%d1\n	bcc.w 9f\n	lea hits,%a0\n	mulu #16,%d1\n	adda.l %d1,%a0\n"
    "	moveq #0,%d1\n	move.w number,%d1\n	move.l %d1,(%a0)+\n	move.l %d0,(%a0)+\n	move.w depth,%d1\n	move.l %d1,(%a0)+\n"
    "	move.w 0x812.w,%d1\n	move.l %d1,(%a0)+\n	addq.w #1,hit_count\n"
    /* the keys of this depth; $FF is another call of IOCS */
    "	move.w number,%d1\n	move.w depth,%d2\n	cmp.w #2,%d2\n	bcc.s 9f\n	cmp.w trig,%d1\n	bne.s 9f\n"
    "	addq.w #1,depth\n	lea inner,%a2\n	lsl.w #3,%d2\n	adda.w %d2,%a2\n"
    "2:	moveq #0,%d1\n	move.b (%a2)+,%d1\n	beq.s 8f\n	moveq #5,%d0\n	cmp.b #0xFF,%d1\n	bne.s 7f\n	moveq #0x7F,%d0\n7:	trap #15\n	bra.s 2b\n"
    "8:	subq.w #1,depth\n	tst.w away\n	beq.s 9f\n	subq.w #1,away\n	move.l left,%sp\n	bra.s 3f\n"
    "9:	movem.l (%sp)+,%d0-%d2/%a0-%a2\n	moveq #-1,%d0\n	rte\n"
    /* press(code), from which a routine can go away */
    "press:	move.l 4(%sp),%d1\n	movem.l %d2-%d7/%a2-%a6,-(%sp)\n	move.l %sp,left\n	moveq #5,%d0\n	trap #15\n"
    "3:	move.w #0x2000,%sr\n	movem.l (%sp)+,%d2-%d7/%a2-%a6\n	rts\n"
    ".data\n.even\n.globl hits,hit_count,depth,inner,trig,away\nleft: .long 0\nnumber: .word 0\nhit_count: .word 0\ndepth: .word 0\ntrig: .word 0\naway: .word 0\n"
    "inner: .space 16\nhits:	.space 800\n.text\n");

static const struct {
    unsigned char outer[8], inside[2][8];
    unsigned short trig, away;
} sets[] = {
    {{0x61, 0xE1}, {{0x61, 0xE1}, {0x61, 0xE1}}, 11, 0},
    {{0x61, 0xE1}, {{0x1E, 0x9E}}, 11, 0},
    {{0x71, 0x2C, 0xAC, 0xF1}, {{0x2C, 0xAC}, {0x1E, 0x9E}}, 13, 0},
    {{0x62, 0xE2}, {{0x61, 0xE1, 0x1E, 0x9E}}, 12, 0},
    {{0x61, 0xE1}, {{0xFF}}, 11, 0},
    {{0x61, 0xE1}, {{0x61, 0xE1}}, 13, 0},
    {{0x62, 0xE2}, {{0x62, 0xE2}}, 12, 0},
    {{0x61, 0xE1}, {{0x62, 0xE2}}, 13, 0},
    /* gone away, and then the same keys again */
    {{0x61, 0xE1, 0x61, 0xE1, 0x1E, 0x9E}, {{0}}, 11, 1},
    {{0x61, 0xE1}, {{0}}, 11, 0},
    {{0x71, 0x2C, 0xAC, 0x2C, 0xAC, 0xF1}, {{0}}, 13, 1},
    {{0x61, 0xE1}, {{0}}, 13, 0},
    {{0x62, 0xE2, 0x62, 0xE2}, {{0}}, 12, 1},
    {{0x62, 0xE2, 0x61, 0xE1}, {{0}}, 12, 0},
    {{0x62, 0xE2, 0x62, 0xE2, 0x61, 0xE1}, {{0x61, 0xE1}}, 12, 1},
    {{0x62, 0xE2, 0x61, 0xE1}, {{0}}, 1, 0}};

int main(void)
{
    static long old[3];
    unsigned long at;
    int i, j, set;

    begin();
    old[0] = CALL(0x25, 0x2B, LONG(trap11));
    old[1] = CALL(0x25, 0x2C, LONG(trap12));
    old[2] = CALL(0x25, 0x2D, LONG(trap13));
    CALL(0x20, 0, 0);
    for (set = 0; set < sizeof sets / sizeof *sets; set++) {
        CALL(0x0C, 0xFE);
        hit_count = 0;
        depth = 0;
        trig = sets[set].trig;
        away = sets[set].away;
        for (j = 0; j < 2; j++) {
            for (i = 0; i < 8; i++) {
                inner[j][i] = sets[set].inside[j][i];
            }
        }
        note(0xCC000000 | set);
        for (i = 0; sets[set].outer[i]; i++) {
            press(sets[set].outer[i]);
        }
        note(W16(0x812));
        at = W32(0x818);
        for (i = 0; i < W16(0x812); i++) {
            at += 2;
            if (at > 0x81C + 126) {
                at = 0x81C;
            }
            note(W16(at));
        }
        for (i = 0; i < hit_count * 4; i++) {
            note(hits[i]);
        }
    }
    for (i = 0; i < 3; i++) {
        CALL(0x25, 0x2B + i, LONG(old[i]));
    }
    CALL(0x0C, 0xFE);
    finish();
}
