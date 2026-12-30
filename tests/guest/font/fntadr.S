/* _FNTADR ($16). D2.W is the pattern, D1.L is the code.
   Prints FNT, then one line per call: D2 D1 D0, eight hex digits each. */
    .text
    .even
    .globl _start
_start:
    pea msg
    .short 0xff09
    addq.l #4, %sp
    lea table, %a3
    moveq #17-1, %d7
next:
    moveq #0, %d2
    move.w (%a3)+, %d2
    move.l (%a3)+, %d1
    move.l %d1, keep_d1
    move.l %d2, keep_d2
    move.l %a3, keep_a3
    move.l %d7, keep_d7
    moveq #22, %d0
    trap #15
    move.l keep_a3, %a3
    move.l keep_d7, %d7
    move.l %d0, keep_d0
    move.l keep_d2, %d0
    bsr hex8
    bsr space
    move.l keep_d1, %d0
    bsr hex8
    bsr space
    move.l keep_d0, %d0
    bsr hex8
    pea crlf
    .short 0xff09
    addq.l #4, %sp
    dbra %d7, next
    clr.w %sp@-
    .short 0xff4c

space:
    move.w #0x20, %sp@-
    .short 0xff02
    addq.l #2, %sp
    rts

hex8:
    moveq #8-1, %d3
    move.l %d0, %d4
1:
    rol.l #4, %d4
    move.l %d4, %d0
    andi.l #0x0F, %d0
    cmpi.b #10, %d0
    bcs 2f
    addi.b #7, %d0
2:
    addi.b #'0', %d0
    move.w %d0, %sp@-
    .short 0xff02
    addq.l #2, %sp
    dbra %d3, 1b
    rts

    .data
    .even
msg:
    .asciz "FNT\r\n"
crlf:
    .asciz "\r\n"
    .even
table:
    .word 0
    .long 0x41
    .word 8
    .long 0
    .word 8
    .long 1
    .word 8
    .long 0x20
    .word 8
    .long 0x41
    .word 8
    .long 0x100
    .word 8
    .long 0x241
    .word 8
    .long 0x00180041
    .word 4
    .long 0
    .word 4
    .long 1
    .word 4
    .long 0x41
    .word 0x0C
    .long 0x41
    .word 0x10
    .long 0x41
    .word 0x18
    .long 0
    .word 0x18
    .long 1
    .word 0x18
    .long 0x41
    .word 6
    .long 0x41

    .bss
    .even
keep_d1:
    .space 4
keep_d2:
    .space 4
keep_d0:
    .space 4
keep_a3:
    .space 4
keep_d7:
    .space 4
