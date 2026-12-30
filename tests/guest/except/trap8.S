/* TRAP #8 sits after a NOP. Its number is not the privilege vector. */
    .text
    .even
    .globl _start
_start:
    nop
    trap #8
