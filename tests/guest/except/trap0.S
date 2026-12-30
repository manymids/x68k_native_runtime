/* TRAP #0 sits after a NOP, and vector 32 is empty. */
    .text
    .even
    .globl _start
_start:
    nop
    trap #0
