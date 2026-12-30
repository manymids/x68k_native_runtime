/* First instructions of the .X. No prologue, so the OS registers survive. */
    .text
    .even
    .global _start
_start:
    movem.l %d0-%d7, dsnap
    movem.l %a0-%a7, asnap
    move.w %sr, ssnap
    lea _start, %a0
    move.l %a0, entry_pc
    jsr report
    .short 0xff00
