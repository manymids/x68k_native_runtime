/* Vector 11 is 0, so _LMUL stays on the host. 2 * 3 leaves 6, and _EXIT2 returns it. */
    .text
    .even
    .globl _start
_start:
    moveq #2, %d0
    moveq #3, %d1
    .short 0xfe00
    move.w %d0, %sp@-
    .short 0xff4c
