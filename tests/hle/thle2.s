* W0.4-a: check the vector-table inferences in spec/api against M0.
*   $FF14         unnamed, vector = presumed undefined handler
*   $FFF5         _INDOSFLG, vector = presumed undefined handler
*   $FF51 / $FF81 _GETPDB via the old and new numbers (same vector on M0)
*   IOCS $E0      vector = presumed undefined handler (called last)

	.text
	.even
start:
	lea	(mysp,pc),sp
	pea	(msg_hello,pc)
	.dc.w	$ff09
	addq.l	#4,sp

	moveq	#-2,d0
	.dc.w	$ff14
	move.l	d0,d7
	lea	(lbl_ff14,pc),a0
	bsr	puthexl

	moveq	#-2,d0
	.dc.w	$fff5			* _INDOSFLG
	move.l	d0,d7
	lea	(lbl_fff5,pc),a0
	bsr	puthexl

	.dc.w	$ff51			* _GETPDB (old number)
	move.l	d0,d6
	.dc.w	$ff81			* _GETPDB
	moveq	#0,d7
	cmp.l	d0,d6
	seq	d7
	ext.w	d7
	ext.l	d7
	lea	(lbl_pdbeq,pc),a0
	bsr	puthexl

	moveq	#-2,d1
	move.l	#$000000e0,d0		* IOCS $E0
	trap	#15
	move.l	d0,d7
	lea	(lbl_ioe0,pc),a0
	bsr	puthexl

	pea	(msg_bye,pc)
	.dc.w	$ff09
	addq.l	#4,sp
	.dc.w	$ff00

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
	.dc.w	$ff02
	addq.l	#2,sp
	dbra	d2,1b
	pea	(msg_crlf,pc)
	.dc.w	$ff09
	addq.l	#4,sp
	rts

	.data
hexdig:		.dc.b	'0123456789ABCDEF'
msg_hello:	.dc.b	'T_HLE2 BEGIN',13,10,0
msg_bye:	.dc.b	'T_HLE2 END',13,10,0
msg_crlf:	.dc.b	13,10,0
lbl_ff14:	.dc.b	'FF14=',0
lbl_fff5:	.dc.b	'FFF5=',0
lbl_pdbeq:	.dc.b	'FF51_EQ_FF81=',0
lbl_ioe0:	.dc.b	'IOCS_E0=',0
	.even

	.bss
		.ds.b	4096
mysp:
	.end	start
