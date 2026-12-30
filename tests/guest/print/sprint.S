/* 16 calls of _PRINT("x\r\n"), then _EXIT2(0).
   D7 is saved across the trap. DOS may clobber it. */
    .text
    .even
    .globl _start
_start:
    moveq #16-1, %d7
again:
    move.l %d7, %sp@-
    pea msg
    .short 0xff09
    addq.l #4, %sp
    move.l %sp@+, %d7
    dbf %d7, again
    clr.w %sp@-
    .short 0xff4c
msg:
    .ascii "x\r\n"
    .byte 0
