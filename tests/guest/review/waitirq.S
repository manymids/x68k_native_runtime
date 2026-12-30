.text
.global _start
.macro iocs function
    moveq #\function,%d0
    trap #15
.endm
_start:
    lea old_key(%pc),%a0
    move.l 0x130,(%a0)
    lea hook_key(%pc),%a0
    move.l %a0,0x130
    lea old_timer(%pc),%a0
    move.l 0x114,(%a0)
    lea hook_timer(%pc),%a0
    move.l %a0,0x114
    lea old_mouse(%pc),%a0
    move.l 0x150,(%a0)
    lea hook_mouse(%pc),%a0
    move.l %a0,0x150
    lea results(%pc),%a3
    iocs 0x7f
    move.l %d0,%d6
    move.l #0x4d4f5645,0xfec
    moveq #0,%d1
    moveq #100,%d2
    iocs 0x79
    move.l %d0,(%a3)
    iocs 0x7f
    sub.l %d6,%d0
    move.l %d0,4(%a3)
    lea old_key(%pc),%a0
    move.l (%a0),0x130
    move.l 4(%a0),0x114
    move.l 8(%a0),0x150
    bra finish
hook_key:
    movem.l %d0-%d7/%a0-%a6,-(%sp)
    moveq #0x4b,%d0
    bsr note
.ifdef NESTED
    moveq #1,%d1
    moveq #50,%d2
    iocs 0x78
    lea results(%pc),%a0
    move.l %d0,8(%a0)
.else
    nop
    nop
    nop
    nop
    nop
    nop
.endif
    movem.l (%sp)+,%d0-%d7/%a0-%a6
    move.l old_key(%pc),-(%sp)
    rts
hook_timer:
    movem.l %d0-%d1/%a0,-(%sp)
    moveq #0x54,%d0
    bsr note
    movem.l (%sp)+,%d0-%d1/%a0
    move.l old_timer(%pc),-(%sp)
    rts
hook_mouse:
    movem.l %d0-%d1/%a0,-(%sp)
    moveq #0x4d,%d0
    bsr note
    movem.l (%sp)+,%d0-%d1/%a0
    move.l old_mouse(%pc),-(%sp)
    rts
note:
    lea n_notes(%pc),%a0
    moveq #0,%d1
    move.w (%a0),%d1
    cmpi.w #40,%d1
    bhs skip_note
    addq.w #1,(%a0)
    lea trace(%pc),%a0
    move.b %d0,(%a0,%d1.w)
skip_note:
    rts
.include "common.inc"
old_key: .long 0
old_timer: .long 0
old_mouse: .long 0
n_notes: .word 0
results:
    .space 12
trace:
    .space 40
end_results:

