/* Read the unmapped IPL window. Vector 2 is 0, so this is a bus error. */
    .text
    .even
    .globl _start
_start:
    move.b 0x00FE0000.l, %d0
