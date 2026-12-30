.text
.global _start
.macro iocs number
    move.l #\number,%d0
    trap #15
.endm
.macro window xl,yt,xr,yb
    moveq #\xl,%d1
    moveq #\yt,%d2
    moveq #\xr,%d3
    moveq #\yb,%d4
    iocs 0xb4
.endm
.macro point x,y
    lea op(%pc),%a1
    move.w #\x,(%a1)
    move.w #\y,2(%a1)
    move.w #0xcafe,4(%a1)
    iocs 0xb7
    lea op(%pc),%a1
    move.w 4(%a1),(%a3)+
.endm
.macro attempt color
    lea op(%pc),%a1
    move.w #9,(%a1)
    move.w #11,2(%a1)
    move.w #\color,4(%a1)
    iocs 0xb6
    move.l %d0,(%a3)+
.endm
.macro paint count
    lea op(%pc),%a1
    move.w #9,(%a1)
    move.w #11,2(%a1)
    move.w #6,4(%a1)
    lea scratch(%pc),%a2
    move.l #0x5a5a5a5a,(%a2)
    move.l %a2,6(%a1)
    lea \count(%a2),%a2
    move.l %a2,10(%a1)
    iocs 0xbc
    move.l %d0,(%a3)+
    lea scratch(%pc),%a2
    move.l (%a2),(%a3)+
.endm
_start:
    lea results(%pc),%a3
    moveq #4,%d1
    iocs 0x10
    iocs 0x90
    window 4,6,19,21
    iocs 0xb5
    window 19,6,4,21
    move.l %d0,(%a3)+
    move.l 0x968,(%a3)+
    move.l 0x96c,(%a3)+
    attempt 2
    window 4,6,19,21
    point 9,11
    window 4,21,19,6
    move.l %d0,(%a3)+
    move.l 0x968,(%a3)+
    move.l 0x96c,(%a3)+
    attempt 4
    window 4,6,19,21
    point 9,11
    iocs 0xb5
    paint 2
    point 4,6
    point 9,11
    point 19,21
    iocs 0xb5
    paint 1024
    point 4,6
    point 9,11
    point 19,21
    bra finish
.include "common.inc"
op:
    .space 16
results:
    .space 64
end_results:
scratch:
    .space 1200

