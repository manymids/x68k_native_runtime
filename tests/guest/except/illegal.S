/* ILLEGAL sits after a NOP. Vector 4 is empty. */
    .text
    .even
    .globl _start
_start:
    nop
    .short 0x4afc
