/* D0's low word is 0 and the bound is -1. Vector 6 is 0, so CHK traps. */
    .text
    .even
    .globl _start
_start:
    chk.w #-1, %d0
