| void exec_call(const void *args, long bytes)
| _EXEC with every register but A7 holding a mark, and all of them kept in
| `regs` after it: D0-D7, A0-A7.
	.text
	.globl	exec_call
exec_call:
	movem.l	%d2-%d7/%a2-%a6,-(%sp)
	movea.l	48(%sp),%a0
	move.l	52(%sp),%d0
	move.l	%sp,saved
	suba.l	%d0,%sp
	movea.l	%sp,%a1
	move.l	%sp,before
	lsr.l	#1,%d0
	subq.l	#1,%d0
1:	move.w	(%a0)+,(%a1)+
	dbra	%d0,1b
	movem.l	marks,%d0-%d7/%a0-%a6
	.short	0xFF4B
	movem.l	%d0-%d7/%a0-%a7,regs
	movea.l	saved,%sp
	movem.l	(%sp)+,%d2-%d7/%a2-%a6
	rts
	.data
marks:	.long	0xD0D0D0D0,0xD1D1D1D1,0xD2D2D2D2,0xD3D3D3D3,0xD4D4D4D4,0xD5D5D5D5,0xD6D6D6D6,0xD7D7D7D7
	.long	0x00A0A0A0,0x00A1A1A0,0x00A2A2A0,0x00A3A3A0,0x00A4A4A0,0x00A5A5A0,0x00A6A6A0
	.globl	child_x, child_end
	.even
child_x:	.incbin "child.x"
child_end:
	.bss
	.globl	regs, before
regs:	.space	64
saved:	.space	4
before:	.space	4
