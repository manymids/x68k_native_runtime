/* The same RESET, with a handler at vector 8. The handler returns 9. */
    .text
    .even
    .globl _start
_start:
    lea handler(%pc), %a0
    move.l %a0, 0x20.w
    reset
    moveq #0, %d0
    move.w %d0, %sp@-
    .short 0xff4c
handler:
    moveq #9, %d0
    move.w %d0, %sp@-
    .short 0xff4c
