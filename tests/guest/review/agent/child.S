| The child of exec.c. $FF0 holds the address of its mailbox. It stores its
| registers at entry there and a copy of its PSP, then does what the first
| letter of its command line says.
	.text
	.globl	_start
_start:
	move.l	%a6,-(%sp)
	movea.l	0xFF0.w,%a6
	move.l	%d0,(%a6)+		| 0 D0
	move.l	%a0,(%a6)+		| 1 A0
	move.l	%a1,(%a6)+		| 2
	move.l	%a2,(%a6)+		| 3
	move.l	%a3,(%a6)+		| 4
	move.l	%a4,(%a6)+		| 5
	addq.l	#4,%sp
	move.l	%sp,(%a6)+		| 6 A7
	move.l	0x1CAA.w,(%a6)+		| 7 the running process
	move.w	#63,%d1
	movea.l	%a0,%a5
1:	move.l	(%a5)+,(%a6)+		| 8 the PSP
	dbra	%d1,1b
	move.b	1(%a2),%d2
	cmp.b	#'X',%d2
	beq	quit
	cmp.b	#'K',%d2
	beq	keep
	cmp.b	#'N',%d2
	beq	code
	cmp.b	#'C',%d2
	beq	shut
	cmp.b	#'G',%d2
	beq	grand
| R: use what is inherited, and leave things behind.
	pea	4.w			| _READ from handle 5
	move.l	%a6,-(%sp)
	move.w	#5,-(%sp)
	.short	0xFF3F
	lea	10(%sp),%sp
	move.l	%d0,4(%a6)		| 73, the bytes at 72
	lea	8(%a6),%a6
	move.w	#0,-(%sp)		| _OPEN, and leave it open
	pea	name(%pc)
	.short	0xFF3D
	addq.l	#6,%sp
	move.l	%d0,(%a6)+		| 74
	pea	0x100.w			| _SETBLOCK, to the small size
	pea	16(%a0)
	move.l	#end+0x200-_start+0xF0,(%sp)
	move.l	(%sp)+,%d3
	addq.l	#4,%sp
	movea.l	0x1CAA.w,%a0
	move.l	%d3,-(%sp)
	pea	16(%a0)
	.short	0xFF4A
	addq.l	#8,%sp
	move.l	%d0,(%a6)+		| 75
	pea	0x100.w			| _MALLOC, and leave it
	.short	0xFF48
	addq.l	#4,%sp
	move.l	%d0,(%a6)+		| 76
	pea	sub(%pc)		| _CHDIR
	.short	0xFF3B
	addq.l	#4,%sp
	move.l	%d0,(%a6)+		| 77
code:	move.w	#0x1234,-(%sp)		| _EXIT2
	.short	0xFF4C
shut:	move.w	#5,-(%sp)		| _CLOSE what is inherited
	.short	0xFF3E
	addq.l	#2,%sp
	bra	code
grand:	move.l	#end-_start+0xF0,-(%sp)	| room for a child of its own
	pea	16(%a0)
	.short	0xFF4A
	addq.l	#8,%sp
	clr.l	-(%sp)			| which ends with $1234
	pea	none(%pc)
	pea	self(%pc)
	clr.w	-(%sp)
	.short	0xFF4B
	lea	14(%sp),%sp
	addq.w	#1,%d0
	move.w	%d0,-(%sp)
	.short	0xFF4C
quit:	.short	0xFF00			| _EXIT
keep:	move.w	#7,-(%sp)		| _KEEPPR
	pea	0x80.w
	.short	0xFF31
name:	.asciz	"\\XNRE\\DATA"
self:	.asciz	"CHILD.X"
none:	.byte	1,'N',0
sub:	.asciz	"\\XNRE\\SUB"
	.balign	4
	.data
	.long	_start			| one relocation
	.bss
	.space	0x30
end:
