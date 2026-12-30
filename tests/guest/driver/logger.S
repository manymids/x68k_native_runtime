| A device driver that notes every request it gets (DOS-007, W6.3). BLOCK 0 is
| a character device, 1 a disk of 64 sectors in memory. Behind the header are
| the places the guest reads and sets.
#ifndef NAME
#if BLOCK
#define NAME "XNRDISK"
#else
#define NAME "XNRCHAR "
#endif
#endif
#ifndef UNITS
#define UNITS 1
#endif
#ifdef SLOW
#define MEDIA 0xFF
#else
#define MEDIA 1
#endif
#ifndef INITS
#define INITS 0
#endif
	.text
	.globl	_start
_start:
#ifdef SECOND
	.long	second
#else
	.long	-1
#endif
#if BLOCK
	.word	0x0000
#else
	.word	ATTRIBUTES
#endif
	.long	strategy, interrupt
#if BLOCK
	.byte	1
	.ascii	NAME
#else
	.ascii	NAME
#endif
	.long	log			| 22
count:	.long	0			| 26 requests so far
fail:	.word	0			| 30 what the next requests answer, once
failon:	.word	-1			| 32 for this command only
regs:	.space	64			| 34 D0-A7 at the first call of the second routine
sregs:	.space	64			| 98 and of the first
srs:	.word	0, 0			| 162 SR in both
args:	.space	96			| 166 what INIT found behind +18
ready:	.word	1			| 262 what the status calls say
#if BLOCK
disk:	.long	store			| 264
bpbs:	.long	bpb, bpb
	.even
bpb:	.word	1024
	.byte	1, 1			| sectors a cluster, FATs
	.word	0			| sectors before them
	.word	32, 64			| entries of the root, sectors
	.byte	0xF9, 1			| kind, sectors a FAT
#ifdef TORN
torn:	.word	-1			| 288 a sector that cannot be read
#endif
#else
letters: .ascii	"ABCDEFGHI\r"		| 264 what is read, again and again
given:	.word	0			| 274
#endif
	.even
request: .long	0
strategy:
	move.l	%a5,request
	tst.l	count
	bne.s	1f
	movem.l	%d0-%d7/%a0-%a7,sregs
	move.w	%sr,srs
1:	rts
interrupt:
	tst.l	count
	bne.s	1f
	movem.l	%d0-%d7/%a0-%a7,regs
	move.w	%sr,srs+2
1:	movem.l	%d0-%d7/%a0-%a6,-(%sp)
	movea.l	request,%a5
	move.l	count,%d7
	cmp.l	#400,%d7
	bcc.w	full
	addq.l	#1,count
	lsl.l	#6,%d7
	lea	log,%a4
	adda.l	%d7,%a4
	movea.l	%a5,%a0
	moveq	#31,%d0
2:	move.b	(%a0)+,(%a4)+
	dbra	%d0,2b
	clr.b	3(%a5)
	clr.b	4(%a5)
	moveq	#0,%d0
	move.b	2(%a5),%d0
	cmp.w	failon,%d0
	bne.s	3f
	move.w	fail,%d1
	move.b	%d1,3(%a5)
	lsr.w	#8,%d1
	move.b	%d1,4(%a5)
	move.w	#-1,failon
	bra.s	done
3:	cmp.w	#13,%d0
	bcc.s	done
	add.w	%d0,%d0
	move.w	table(%pc,%d0.w),%d0
	jsr	table(%pc,%d0.w)
done:	movea.l	%a5,%a0
	moveq	#31,%d0
4:	move.b	(%a0)+,(%a4)+
	dbra	%d0,4b
full:	movem.l	(%sp)+,%d0-%d7/%a0-%a6
	rts
table:	.word	init-table, media-table, none-table, input-table, input-table, sense-table, status-table
	.word	none-table, output-table, output-table, status-table, none-table, output-table
none:	rts
init:	movea.l	18(%a5),%a0
	lea	args,%a1
	moveq	#95,%d0
1:	move.b	(%a0)+,(%a1)+
	dbra	%d0,1b
#ifdef LEAVES
	move.l	#_start,14(%a5)
#else
	move.l	#end,14(%a5)
#endif
#if BLOCK
	move.b	#UNITS,13(%a5)
	move.l	#bpbs,18(%a5)
	lea	store,%a0
	move.w	#16383,%d0
1:	clr.l	(%a0)+
	dbra	%d0,1b
	move.l	#0xF9FFFF00,store
#endif
	pea	hello(%pc)
	.short	0xFF09
	addq.l	#4,%sp
	move.w	#INITS,%d0
	move.b	%d0,3(%a5)
	lsr.w	#8,%d0
	move.b	%d0,4(%a5)
	rts
hello:	.asciz	"driver\r\n"
	.even
#if BLOCK
media:	move.b	#MEDIA,14(%a5)
	rts
| Address, how many sectors, the first.
place:	movea.l	14(%a5),%a0
	move.l	22(%a5),%d1
	moveq	#10,%d2
	lsl.l	%d2,%d1
	lea	store,%a1
	adda.l	%d1,%a1
	move.l	18(%a5),%d1
	lsl.l	%d2,%d1
	rts
input:
#ifdef SLOW
	move.l	#SLOW,%d0
1:	subq.l	#1,%d0
	bne.s	1b
#endif
#ifdef TORN
	move.w	24(%a5),%d0
	cmp.w	torn,%d0
	bne.s	1f
	move.b	#8,3(%a5)
	rts
1:
#endif
	bsr.s	place
1:	subq.l	#1,%d1
	bcs.s	2f
	move.b	(%a1)+,(%a0)+
	bra.s	1b
2:	rts
output:	bsr.s	place
1:	subq.l	#1,%d1
	bcs.s	2f
	move.b	(%a0)+,(%a1)+
	bra.s	1b
2:	rts
#else
media:	rts
| Letters from A on, and a line of ten.
input:	movea.l	14(%a5),%a0
	move.l	18(%a5),%d1
1:	subq.l	#1,%d1
	bcs.s	2f
	bsr.s	letter
	move.b	%d0,(%a0)+
	addq.w	#1,given
	bra.s	1b
2:	rts
letter:	moveq	#0,%d0
	move.w	given,%d0
	divu	#10,%d0
	swap	%d0
	lea	letters,%a2
	move.b	0(%a2,%d0.w),%d0
	rts
#ifdef NESTS
| Another driver has a request before this one has read its own. What it reads
| then goes to `args`, one byte for each request.
output:	move.w	#'n',-(%sp)
	.short	0xFF04
	addq.l	#2,%sp
	move.l	count,%d0
	cmp.l	#96,%d0
	bcc.s	1f
	lea	args,%a1
	movea.l	14(%a5),%a0
	move.b	(%a0),0(%a1,%d0.l)
1:	rts
#else
output:	rts
#endif
#endif
#ifdef SECOND
| Another device in the same file. It does nothing.
second:	.long	-1
	.word	0x8000
	.long	nothing, first
	.ascii	SECOND
first:	move.l	%a5,-(%sp)
	movea.l	request,%a5
	clr.b	3(%a5)
	clr.b	4(%a5)
	tst.b	2(%a5)
	bne.s	1f
	move.l	#end,14(%a5)
	addq.l	#1,seconds
1:	movea.l	(%sp)+,%a5
	rts
nothing: move.l	%a5,request
	rts
seconds: .long	0
#endif
sense:	
#if !BLOCK
	bsr.s	letter
	move.b	%d0,13(%a5)
#else
	move.b	#0x42,13(%a5)
#endif
	rts
status:	tst.w	ready
	bne.s	1f
	move.b	#1,3(%a5)
1:	rts
	.even
log:	.space	25600
#if BLOCK
store:	.space	65536
#endif
end:
