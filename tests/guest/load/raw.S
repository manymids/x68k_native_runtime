| A child that runs wherever it is put. $FF0 holds the address of its mailbox.
	.text
	.globl	_start
_start:
	move.l	%a6,-(%sp)
	movea.l	0xFF0.w,%a6
	movem.l	%d0/%a0-%a4,(%a6)
	addq.l	#4,%sp
	move.l	%sp,24(%a6)
	lea	_start(%pc),%a5
	move.l	%a5,28(%a6)
	move.w	#0x1234,-(%sp)
	.short	0xFF4C
	.balign	4
