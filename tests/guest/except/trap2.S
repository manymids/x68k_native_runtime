/* TRAP #2 sits after a NOP. Its number is not the bus-error vector. */
    .text
    .even
    .globl _start
_start:
    nop
    trap #2
