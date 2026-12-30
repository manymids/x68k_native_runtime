/* A call from which a handler can come back: go(opcode, words) pushes seven
   words, marks the registers and makes the call. Whatever is entered instead,
   onctrl, onexit or onerr, stores what it finds and goes on behind the call. */
#include "../exec/common.h"

#define W16(address) (*(volatile unsigned short *)(address))

extern void onexit(void), onctrl(void), onerr(void);
extern void go(long opcode, const void *words);
extern char behind[]; /* the address after the call that go makes */
extern unsigned long seen[], ret_sp, sr_seen, stackdump[];
extern unsigned short which;

__asm__(
    ".text\n.even\n"
    "onexit: move.w #1,which\n\tbra.w common\n"
    "onctrl: move.w #2,which\n\tbra.w common\n"
    "onerr:  move.w #3,which\n\tbra.w common\n"
    "common: movem.l %d0-%d7/%a0-%a7,seen\n"
    "\t.short 0x40E7\n" /* move.w sr,-(sp) */
    "\tmoveq #0,%d0\n\tmove.w (%sp)+,%d0\n\tmove.l %d0,sr_seen\n"
    "\tlea stackdump,%a1\n\tmove.l %sp,%a0\n\tmoveq #3,%d0\n"
    "1:\tmove.l (%a0)+,(%a1)+\n\tdbra %d0,1b\n"
    "\tmove.l ret_sp,%sp\n\tmove.l ret_to,-(%sp)\n\trts\n"
    "go:\tmovem.l %d2-%d7/%a2-%a6,-(%sp)\n"
    "\tmove.l 48(%sp),%d0\n\tmove.w %d0,1f\n\tmove.l 52(%sp),%a0\n"
    "\tmove.l %sp,ret_sp\n\tmove.l #2f,ret_to\n"
    "\tlea 14(%a0),%a0\n\tmoveq #6,%d1\n"
    "3:\tmove.w -(%a0),-(%sp)\n\tdbra %d1,3b\n"
    "\tmove.w #0x99,which\n\tmovem.l marks,%d0-%d7/%a0-%a5\n\tnop\n"
    "1:\t.short 0xFF30\n"
    "behind:\n"
    "\tlea 14(%sp),%sp\n\tmovem.l %d0-%d7/%a0-%a7,seen\n"
    "2:\tmovem.l (%sp)+,%d2-%d7/%a2-%a6\n\trts\n"
    ".data\n.even\n"
    "which:\t.word 0\n"
    "marks:\t.long 0xD0D0,0xD1D1,0xD2D2,0xD3D3,0xD4D4,0xD5D5,0xD6D6,0xD7D7\n"
    "\t.long 0xA0A0,0xA1A1,0xA2A2,0xA3A3,0xA4A4,0xA5A5\n"
    "ret_to:\t.long 0\nret_sp:\t.long 0\nsr_seen: .long 0\n"
    "seen:\t.space 64\nstackdump: .space 16\n"
    ".globl behind,which,seen,ret_sp,sr_seen,stackdump\n.text\n");

/* The table is known before the end, so that a guest that stops shows it. */
static void begin(void)
{
    long s = CALL(0x20, LONG(0));

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    CALL(0x20, LONG(s));
}
