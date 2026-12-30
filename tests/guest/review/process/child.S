	.text
	.globl _start
_start:
	move.b 1(%a2),%d0
	cmp.b #'K',%d0
	beq keep
	cmp.b #'G',%d0
	beq grand
	move.w #0x3456,-(%sp)
	.short 0xff4c
keep:
	move.w #0x23,-(%sp)
	pea 0x160.w
	.short 0xff31
grand:
	pea 0x380.w
	pea 16(%a0)
	.short 0xff4a
	addq.l #8,%sp
	tst.l %d0
	bne fail
	clr.l -(%sp)
	pea command(%pc)
	pea filename(%pc)
	clr.w -(%sp)
	.short 0xff4b
	lea 14(%sp),%sp
	addq.w #2,%d0
	move.w %d0,-(%sp)
	.short 0xff4c
fail:
	move.w #0x9999,-(%sp)
	.short 0xff4c
filename: .asciz "CHILD.X"
command: .byte 1,'N',0
	.even
