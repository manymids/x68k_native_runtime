/* Five faults share two handlers, then _EXIT2 returns 5.
   The skip handler adds 2 to the stacked PC, so the faulting word is not run again.
   TRAP #0 returns to the next instruction, so its handler only counts. */
    .text
    .even
    .globl _start
_start:
    lea skip(%pc), %a0
    move.l %a0, 0x10.w
    move.l %a0, 0x28.w
    move.l %a0, 0x2c.w
    lea trap0(%pc), %a0
    move.l %a0, 0x80.w
    moveq #0, %d0
    trap #0
    .short 0xa000
    .short 0x4afc
    .short 0xfe00
    .short 0xff00
    clr.l 0x2c.w
    move.w %d0, %sp@-
    .short 0xff4c
trap0:
    addq.l #1, %d0
    rte
skip:
    addq.l #2, 2(%sp)
    addq.l #1, %d0
    rte
