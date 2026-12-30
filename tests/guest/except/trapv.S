/* Set V, then TRAPV. Vector 7 is 0. The faulting instruction is TRAPV. */
    .text
    .even
    .globl _start
_start:
    ori.b #2, %ccr
    trapv
