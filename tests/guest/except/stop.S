/* TRAP #1 enters supervisor mode, then STOP halts the CPU. */
    .text
    .even
    .globl _start
_start:
    lea handler(%pc), %a0
    move.l %a0, 0x84.w
    trap #1
handler:
    stop #0x2700
