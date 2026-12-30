/* The A-line opcode sits after a NOP. Vector 10 is empty. */
    .text
    .even
    .globl _start
_start:
    nop
    .short 0xa123
