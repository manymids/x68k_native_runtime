/* An F-line opcode that is neither DOS nor FE. Vector 11 is empty. */
    .text
    .even
    .globl _start
_start:
    nop
    .short 0xf123
