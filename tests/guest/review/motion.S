.text
.global _start
.macro iocs number
    moveq #\number,%d0
    trap #15
.endm
_start:
    iocs 0x72
    move.l #0x00c800c8,%d1
    iocs 0x76
    lea results(%pc),%a3
    iocs 0x75
    move.l %d0,(%a3)+
    iocs 0x7f
    move.l %d0,%d6
    move.l #0x4d4f5645,0xfec
    iocs 0
    swap %d0
    swap %d0
    move.l %d0,(%a3)+
    iocs 0x75
    move.l %d0,(%a3)+
    iocs 0x7f
    sub.l %d6,%d0
    move.l %d0,(%a3)+
    iocs 0
    move.l %d0,(%a3)+
    iocs 0x75
    move.l %d0,(%a3)+
    iocs 0x7f
    sub.l %d6,%d0
    move.l %d0,(%a3)+
    bra finish
.include "common.inc"
results:
    .space 28
end_results:

