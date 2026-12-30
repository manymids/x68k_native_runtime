* W0.2-d: HLE comparison probe (run68x / v68 / M0)
* Prints each result on its own line so outputs can be diffed.
* Call numbers are taken from run68x doscall.c / iocscall.c / line_f.c
* and v68 v68doscall.c / v68fecall.c.

	.text
	.even
start:
	lea	(mysp,pc),sp

	pea	(msg_hello,pc)
	.dc.w	$ff09			* _PRINT
	addq.l	#4,sp

	.dc.w	$ff30			* _VERNUM
	move.l	d0,d7
	lea	(lbl_ver,pc),a0
	bsr	puthexl

	move.l	#12345,d0		* FE _LMUL
	move.l	#-678,d1
	.dc.w	$fe00
	move.l	d0,d7
	lea	(lbl_lmul,pc),a0
	bsr	puthexl

	lea	(buf,pc),a0		* FE _LTOS
	move.l	d7,d0
	.dc.w	$fe11
	clr.b	(a0)
	pea	(lbl_ltos,pc)
	.dc.w	$ff09
	pea	(buf,pc)
	.dc.w	$ff09
	addq.l	#8,sp
	bsr	crlf

	move.l	#100,d0			* FE _LDIV by zero: expect C=1
	moveq	#0,d1
	.dc.w	$fe01
	scs	d7
	ext.w	d7
	ext.l	d7
	lea	(lbl_ldiv0,pc),a0
	bsr	puthexl

	move.l	#-100,d0		* FE _LDIV -100/7
	moveq	#7,d1
	.dc.w	$fe01
	move.l	d0,d7
	lea	(lbl_ldiv,pc),a0
	bsr	puthexl

	move.l	#4096,-(sp)		* _MALLOC 4096
	.dc.w	$ff48
	addq.l	#4,sp
	move.l	d0,d6
	move.l	d0,d7			* address/size is environment dependent
	lea	(lbl_malloc,pc),a0
	bsr	puthexl

	move.l	d6,-(sp)		* _MFREE
	.dc.w	$ff49
	addq.l	#4,sp
	move.l	d0,d7
	lea	(lbl_mfree,pc),a0
	bsr	puthexl

	clr.w	-(sp)			* _OPEN nonexistent file, mode 0
	pea	(fname,pc)
	.dc.w	$ff3d
	addq.l	#6,sp
	move.l	d0,d7
	lea	(lbl_open,pc),a0
	bsr	puthexl

	moveq	#$21,d0			* IOCS _B_PRINT
	lea	(msg_iocs,pc),a1
	trap	#15

	pea	(msg_bye,pc)
	.dc.w	$ff09
	addq.l	#4,sp
	.dc.w	$ff00			* _EXIT

* a0 = label, d7 = value
puthexl:
	move.l	a0,-(sp)
	.dc.w	$ff09
	addq.l	#4,sp
	moveq	#7,d2
1:	rol.l	#4,d7
	move.w	d7,d1
	andi.w	#$f,d1
	move.b	(hexdig,pc,d1.w),d1
	move.w	d1,-(sp)
	.dc.w	$ff02			* _PUTCHAR
	addq.l	#2,sp
	dbra	d2,1b
crlf:
	pea	(msg_crlf,pc)
	.dc.w	$ff09
	addq.l	#4,sp
	rts

	.data
hexdig:		.dc.b	'0123456789ABCDEF'
msg_hello:	.dc.b	'T_HLE1 BEGIN',13,10,0
msg_iocs:	.dc.b	'IOCS B_PRINT OK',13,10,0
msg_bye:	.dc.b	'T_HLE1 END',13,10,0
msg_crlf:	.dc.b	13,10,0
lbl_ver:	.dc.b	'VERNUM=',0
lbl_lmul:	.dc.b	'LMUL=',0
lbl_ltos:	.dc.b	'LTOS=',0
lbl_ldiv0:	.dc.b	'LDIV0_C=',0
lbl_ldiv:	.dc.b	'LDIV=',0
lbl_malloc:	.dc.b	'MALLOC=',0
lbl_mfree:	.dc.b	'MFREE=',0
lbl_open:	.dc.b	'OPEN=',0
fname:		.dc.b	'NOFILE.$$$',0
	.even

	.bss
buf:		.ds.b	64
		.ds.b	4096
mysp:
	.end	start
