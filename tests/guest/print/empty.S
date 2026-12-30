/* _EXIT2(0) and nothing else. Baseline for the _PRINT loop. */
    .text
    .even
    .globl _start
_start:
    clr.w %sp@-
    .short 0xff4c
