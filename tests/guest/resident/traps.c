/* BREAK, COPY and CTRL+C call TRAP #11 to #13 before their key is in the buffer
   (T-TSR-001, W6.2): without a routine of the program, and with one. */
#define MARKER (0x54524130 + PART) /* TRA1 */
#define TABLE 1000
#include "go.h"

extern void trap10(void), trap11(void), trap12(void), trap13(void), trap14(void);
extern unsigned long hits[100];
extern volatile unsigned short hit_count;
__asm__(
    ".text\n.even\n"
    "trap10:	move.w #10,number\n	bra.s 1f\ntrap11:	move.w #11,number\n	bra.s 1f\ntrap12:	move.w #12,number\n	bra.s 1f\n"
    "trap13:	move.w #13,number\n	bra.s 1f\ntrap14:	move.w #14,number\n"
    /* which, D0, the mode it came from, its own, and the keys there are */
    "1:	movem.l %d0-%d2/%a0-%a1,-(%sp)\n	lea hits,%a0\n	move.w hit_count,%d1\n	mulu #20,%d1\n	adda.l %d1,%a0\n"
    "	moveq #0,%d1\n	move.w number,%d1\n	move.l %d1,(%a0)+\n	move.l %d0,(%a0)+\n	move.w 20(%sp),%d1\n	and.w #0xFF00,%d1\n"
    "	move.l %d1,(%a0)+\n	move.w %sr,%d1\n	and.w #0xFF00,%d1\n	move.l %d1,(%a0)+\n	move.w 0x812.w,%d1\n	move.l %d1,(%a0)+\n"
    "	addq.w #1,hit_count\n	movem.l (%sp)+,%d0-%d2/%a0-%a1\n	moveq #-1,%d0\n	rte\n"
    ".data\n.even\n.globl hits,hit_count\nnumber: .word 0\nhit_count: .word 0\nhits:	.space 400\n.text\n");

static long key(long code)
{
    register long d0 asm("d0") = 5;
    register long d1 asm("d1") = code;

    asm volatile("trap #15" : "+d"(d0), "+d"(d1) : : "d2", "a0", "a1", "cc", "memory");
    return d0;
}

static const unsigned char keys[][8] = {
    {0x1E, 0x61, 0xE1}, {0x1E, 0x70, 0x61, 0xE1, 0xF0}, {0x1E, 0x71, 0x61, 0xE1, 0xF1}, {0x1E, 0x71, 0x2C, 0xAC, 0xF1},
    {0x1E, 0x62, 0xE2}, {0x1E, 0x70, 0x62, 0xE2, 0xF0}, {0x1E, 0x71, 0x62, 0xE2, 0xF1}, {0x1E, 0x72, 0x61, 0xE1, 0xF2},
    {0x1E, 0x73, 0x61, 0xE1, 0xF3}, {0x1E, 0x70, 0x71, 0x2C, 0xAC, 0xF1, 0xF0}, {0x1E, 0x71, 0x1F, 0x9F, 0xF1}};

int main(void)
{
    void *const mine[] = {trap10, trap11, trap12, trap13, trap14};
    static long old[5];
    unsigned long at;
    long s;
    int taken, set, i;

    begin();
    for (taken = 0; taken < 2; taken++) {
        for (i = 0; taken && i < 5; i++) {
            old[i] = CALL(0x25, 0x2A + i, LONG(mine[i]));
        }
        for (set = 0; set < 11; set++) {
            if (!taken && set >= 4 && set <= 6) {
                continue; /* COPY goes to the printer there */
            }
            CALL(0x0C, 0xFE);
            hit_count = 0;
            note(0xCC000000 | taken << 8 | set);
            for (i = 0; keys[set][i]; i++) {
                key(keys[set][i]);
            }
            s = CALL(0x20, LONG(0));
            note(W16(0x812));
            at = W32(0x818);
            for (i = 0; i < W16(0x812); i++) {
                at += 2;
                if (at > 0x81C + 126) {
                    at = 0x81C;
                }
                note(W16(at));
            }
            CALL(0x20, LONG(s));
            for (i = 0; i < hit_count * 5; i++) {
                note(hits[i]);
            }
        }
    }
    for (i = 0; i < 5; i++) {
        CALL(0x25, 0x2A + i, LONG(old[i]));
    }
    CALL(0x0C, 0xFE);
    CALL(0x20, 0, 0);
    finish();
}
