	.data
	.globl child_x, child_end
	.even
child_x:	.incbin "kid.x"
child_end:
	.globl exec_call,before,regs
	.text
exec_call:
	movem.l	%d2-%d7/%a2-%a6,-(%sp)
	movea.l	48(%sp),%a0
	move.l	52(%sp),%d0
	move.l	%sp,saved
	suba.l	%d0,%sp
	movea.l	%sp,%a1
	lsr.l	#1,%d0
	subq.l	#1,%d0
1:	move.w	(%a0)+,(%a1)+
	dbra	%d0,1b
	.short	0xFF4B
	move.l %d0,regs
	movea.l	saved,%sp
	movem.l	(%sp)+,%d2-%d7/%a2-%a6
	rts
	.bss
regs:	.space 64
before:	.space 4
saved:	.space 4
