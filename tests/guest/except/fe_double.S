/* Double FE calls through the host: (1.5 + 2.5 - 0.5) * 6 / 3 is 7, and _EXIT2 returns it. */
    .text
    .even
    .globl _start
_start:
    move.l #0x3ff80000, %d0
    moveq #0, %d1
    moveq #0, %d3
    move.l #0x40040000, %d2
    .short 0xfe2b
    move.l #0x3fe00000, %d2
    .short 0xfe2c
    move.l #0x40180000, %d2
    .short 0xfe2d
    move.l #0x40080000, %d2
    .short 0xfe2e
    .short 0xfe1b
    move.w %d0, %sp@-
    .short 0xff4c
