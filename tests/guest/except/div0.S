/* D1 is 0 at entry. Vector 5 is 0, so this is a zero divide. */
    .text
    .even
    .globl _start
_start:
    divu.w %d1, %d0
