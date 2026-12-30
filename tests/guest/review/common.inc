finish:
    lea results(%pc),%a0
    move.l %a0,0xfe4
    move.l #end_results-results,0xfe8
    move.l #0x52455633,0xfe0
    lea hexbuf(%pc),%a1
    move.l %a1,%a2
    move.w #(end_results-results)-1,%d7
hexbyte:
    moveq #0,%d2
    move.b (%a0)+,%d2
    move.b %d2,%d3
    lsr.b #4,%d2
    bsr nibble
    move.b %d3,%d2
    bsr nibble
    dbra %d7,hexbyte
    clr.b (%a1)
    move.l %a2,-(%sp)
    .word 0xff09
    addq.l #4,%sp
    .word 0xff00
nibble:
    andi.b #15,%d2
    addi.b #48,%d2
    cmpi.b #57,%d2
    bls.s ascii
    addq.b #7,%d2
ascii:
    move.b %d2,(%a1)+
    rts
hexbuf:
    .space 2*(end_results-results)+1
    .even

