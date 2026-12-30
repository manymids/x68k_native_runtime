/* Word read at an odd address. Vector 3 is 0, so this is an address error. */
    .text
    .even
    .globl _start
_start:
    move.w 1(%a0), %d0
