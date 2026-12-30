/* Locate (0,10), print A, exit. TVRAM is read by the host afterwards. */
    .text
    .even
    .globl _start
_start:
    moveq #0, %d1
    moveq #10, %d2
    moveq #0x23, %d0
    trap #15
    moveq #0x41, %d1
    moveq #0x20, %d0
    trap #15
    clr.w %sp@-
    .short 0xff4c
