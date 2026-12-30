/* Calls from inside interrupts and from routines of the guest that a call
   enters (T-ABI-004). PART 1: an interrupt in a loop, 2: an interrupt while a
   call waits for a key, 3: IOCS vectors, traps and traps in traps.
   Nothing noted depends on when the interrupts come. */
#define MARKER (0x52454E30 + PART) /* REN1 on */
#include "../exec/common.h"

#define ROUNDS 12

static volatile int rounds;
static volatile long inside[ROUNDS * 40];
static volatile int used;
static void (*volatile work)(void);

static void say(long value)
{
    if (used < ROUNDS * 40) inside[used++] = value;
}

/* IOCS from C, and which registers it changed: D3 to D7 and A2 to A6. */
extern long iocs_kept(long number, long d1, long d2, const void *a1);
extern long lost;
extern void irq(void), trap(void), hook(void), spin(volatile int *flag, long *out);
extern long trap_down(long depth);
extern unsigned long sr_now(void), sp_now(void);
__asm__(
    "	.text\n	.even\n"
    "iocs_kept:	movem.l %d2-%d7/%a2-%a6,-(%sp)\n"
    "	move.l 48(%sp),%d0\n	move.l 52(%sp),%d1\n	move.l 56(%sp),%d2\n	move.l 60(%sp),%a1\n"
    "	movem.l pattern,%d3-%d7/%a2-%a6\n	trap #15\n"
    "	movem.l %d3-%d7/%a2-%a6,seen\n	lea seen,%a0\n	lea pattern,%a1\n	moveq #9,%d1\n"
    "1:	cmpm.l (%a0)+,(%a1)+\n	beq.s 2f\n	addq.l #1,lost\n2:	dbra %d1,1b\n"
    "	movem.l (%sp)+,%d2-%d7/%a2-%a6\n	rts\n"
    "irq:	movem.l %d0-%d7/%a0-%a6,-(%sp)\n	move.l work,%a0\n	jsr (%a0)\n	movem.l (%sp)+,%d0-%d7/%a0-%a6\n	rte\n"
    /* every register and the flags hold something until the flag is set */
    "spin:	movem.l %d2-%d7/%a2-%a6,-(%sp)\n	move.l 48(%sp),%a0\n	move.l 52(%sp),-(%sp)\n"
    "	movem.l full,%d0-%d7/%a1-%a6\n	move.w #0x1B,%ccr\n"
    "1:	move.w %sr,flags\n	tst.l (%a0)\n	beq.s 1b\n"
    "	move.l %a0,-(%sp)\n	move.l 4(%sp),%a0\n	movem.l %d0-%d7/%a1-%a6,(%a0)\n	addq.l #8,%sp\n"
    "	movem.l (%sp)+,%d2-%d7/%a2-%a6\n	rts\n"
    /* TRAP #0 with a depth in D0: a call or two, and itself again */
    "trap_down:	move.l 4(%sp),%d0\n	trap #0\n	rts\n"
    "trap:	movem.l %d1-%d7/%a0-%a6,-(%sp)\n	move.l %d0,-(%sp)\n	jsr trapped\n	addq.l #4,%sp\n	movem.l (%sp)+,%d1-%d7/%a0-%a6\n	ori.w #0x11,(%sp)\n	rte\n"
    /* in place of an IOCS call: a note, and the old routine */
    "hook:	movem.l %d0-%d7/%a0-%a6,-(%sp)\n	jsr hooked\n	movem.l (%sp)+,%d0-%d7/%a0-%a6\n	move.l old,-(%sp)\n	rts\n"
    "sr_now:	move.w %sr,%d0\n	and.l #0xFFFF,%d0\n	rts\n"
    "sp_now:	move.l %sp,%d0\n	rts\n"
    "	.data\n	.even\n"
    "pattern:	.long 0x33333333,0x44444444,0x55555555,0x66666666,0x77777777,0xA2A2A2A2,0xA3A3A3A3,0xA4A4A4A4,0xA5A5A5A5,0xA6A6A6A6\n"
    "full:	.long 0xD0D1D2D3,0xD1D1D1D1,0xD2D2D2D2,0xD3D3D3D3,0xD4D4D4D4,0xD5D5D5D5,0xD6D6D6D6,0xD7D7D7D7,0xA1A1A1A1,0xA2A2A2A2,0xA3A3A3A3,0xA4A4A4A4,0xA5A5A5A5,0xA6A6A6A6\n"
    "	.globl lost,old,flags\n"
    "lost:	.long 0\nold:	.long 0\nflags:	.long 0\nseen:	.space 40\n	.text\n");
extern unsigned long old;

static long iocs(long number, long d1, long d2, const void *a1)
{
    return iocs_kept(number, d1, d2, a1);
}

/* The state of the interrupt before and after what `body` does. */
static void around(void (*body)(void))
{
    unsigned long sr = sr_now(), sp = sp_now();

    say(sr & 0xFF00);
    body();
    say(sr_now() & 0xFF00);
    say(sp_now() - sp);
}

static void all_calls(void)
{
    char buffer[8];
    long block, handle;

    say(dos(0x51, 0, 0) - 16 - me);
    say(dos(0x30, 0, 0));
    say(dos(0x19, 0, 0));
    say(CALL(0x20, 0, 0));
    block = CALL(0x48, 0, 100);
    say(block > 0);
    say(CALL(0x49, LONG(block)));
    handle = CALL(0x3D, LONG("DATA"), 0);
    say(handle);
    say(CALL(0x3F, handle, LONG(buffer), LONG(4)));
    say(*(long *)buffer);
    say(CALL(0x3E, handle));
    say(CALL(0x3D, LONG("NONE"), 0));
    say(iocs(0x01, 0, 0, 0));
    say(iocs(0x23, 3 << 16 | rounds, 0, 0) >= 0);
    say(iocs(0x81, 0, 0, 0));
}

static void busy_work(void)
{
    if (rounds >= ROUNDS) return;
    around(all_calls);
    rounds++;
}

static void arm(void (*body)(void))
{
    rounds = 0;
    work = body;
    iocs(0x6C, 0, 0, 0);
    note(iocs(0x6C, 1, 0, irq));
}

static void disarm(void)
{
    iocs(0x6C, 0, 0, 0);
}

static void report(void)
{
    int i;

    note(used);
    for (i = 0; i < used; i++) note(inside[i]);
    note(lost);
    used = 0;
}

#if PART == 1
static volatile int done;

static void busy(void)
{
    busy_work();
    if (rounds == ROUNDS) done = 1;
}

static void part(void)
{
    extern unsigned short flags;
    static long registers[14];
    int i;

    arm(busy);
    spin(&done, registers);
    disarm();
    for (i = 0; i < 14; i++) note(registers[i]);
    note(flags & 0xFF00);
    report();
}
#endif

#if PART == 2
static const char *volatile keys;

/* A few interrupts with calls of IOCS, then a key. DOS is waiting, so that
   there is none of its calls here. */
static void type_work(void)
{
    static const char codes[] = "1234567890-^\\\b\tqwertyuiop@[\rasdfghjkl;:]zxcvbnm,./_ ";
    int i;

    if (++rounds % 4 || !*keys) return;
    say(sr_now() & 0xFF00);
    say(iocs(0x81, 0, 0, 0));
    say(iocs(0x01, 0, 0, 0) == 0);
    for (i = 0; codes[i] && codes[i] != *keys; i++) {
    }
    keys++;
    iocs(0x05, i + 2, 0, 0);
    say(sr_now() & 0xFF00);
}

static void part(void)
{
    static unsigned char buffer[40];
    long i;

    CALL(0x0C, 0xFE, 0);
    keys = "";
    arm(type_work);
    keys = "a";
    note(iocs(0x00, 0, 0, 0) & 0xFFFF);
    keys = "b";
    note(dos(0x08, 0, 0));
    keys = "c";
    note(dos(0x07, 0, 0));
    keys = "d";
    note(dos(0x01, 0, 0));
    keys = "e";
    note(CALL(0x1B, 0));
    keys = "fgh\bi\r";
    buffer[0] = 20;
    note(CALL(0x0A, LONG(buffer)));
    for (i = 0; i < 8; i++) note(buffer[i]);
    keys = "jk\blm\r";
    note(CALL(0x1C, LONG(buffer), 0));
    for (i = 0; i < 8; i++) note(buffer[i]);
    keys = "nop\b\bq\r";
    note(CALL(0x3F, 0, LONG(buffer), LONG(30)));
    for (i = 0; i < 6; i++) note(buffer[i]);
    disarm();
    report();
}
#endif

#if PART == 3
long trapped(long depth)
{
    unsigned long sp = sp_now();
    long below = 0;

    say(depth);
    say(sr_now() & 0xFF00);
    say(CALL(0x20, 0, 0));
    say(dos(0x51, 0, 0) - 16 - me);
    if (depth > 0) below = trap_down(depth - 1);
    say(below);
    say(iocs(0x81, 0, 0, 0));
    say(sp_now() - sp);
    return depth * 3 + below;
}

void hooked(void)
{
    say(0x486F6F6B);
    say(sr_now() & 0xFF00);
    say(iocs(0x23, 7 << 16 | 4, 0, 0) >= 0);
    say(dos(0x30, 0, 0));
}

static void part(void)
{
    long i, before;

    before = CALL(0x25, 0x20, LONG(trap));
    for (i = 0; i < 6; i++) note(trap_down(i));
    CALL(0x25, 0x20, LONG(before));
    report();
    /* _B_PRINT through a routine of the guest, set by DOS and by IOCS */
    old = CALL(0x35, 0x121);
    note(CALL(0x25, 0x121, LONG(hook)) == old);
    iocs(0x21, 0, 0, "one");
    note(iocs(0x23, -1, 0, 0));
    note(iocs(0x80, 0x121, 0, (void *)old) == (long)hook);
    iocs(0x21, 0, 0, "two");
    note(iocs(0x23, -1, 0, 0));
    note(iocs(0x80, 0x121, 0, hook) == old);
    iocs(0x21, 0, 0, "three");
    note(iocs(0x23, -1, 0, 0));
    iocs(0x80, 0x121, 0, (void *)old);
    report();
    /* and an interrupt in the middle of all of it */
    arm(busy_work);
    CALL(0x25, 0x20, LONG(trap));
    while (rounds < ROUNDS) {
    }
    disarm();
    CALL(0x25, 0x20, LONG(before));
    report();
}
#endif

#if PART == 4
/* DOS from the interrupt while the program waits in DOS. `dos` keeps the
   number of its call in one place for all, so that a call inside would change
   the one that waits: here each call has its own code. */
#define CLOBBERED "d1", "d2", "a0", "a1", "a2", "cc", "memory"
#define DOS_0(number) ({ register long d0 asm("d0"); \
    __asm__ volatile(".short " #number : "=d"(d0) : : CLOBBERED); d0; })
#define DOS_L(number, value) ({ register long d0 asm("d0"); \
    __asm__ volatile("move.l %1,-(%%sp)\n\t.short " #number "\n\taddq.l #4,%%sp" \
                     : "=d"(d0) : "a"((long)(value)) : CLOBBERED); d0; })
#define DOS_LW(number, value) ({ register long d0 asm("d0"); \
    __asm__ volatile("clr.w -(%%sp)\n\tmove.l %1,-(%%sp)\n\t.short " #number "\n\taddq.l #6,%%sp" \
                     : "=d"(d0) : "a"((long)(value)) : CLOBBERED); d0; })
static const char *volatile keys;

static void inner(void)
{
    long block;

    say(DOS_0(0xFF51) - 16 - me);
    say(DOS_0(0xFF30));
    say(DOS_0(0xFF19));
    say(DOS_0(0xFF2A) != 0);
    block = DOS_L(0xFF48, 100);
    say(block > 0);
    say(DOS_L(0xFF49, block));
    say(DOS_LW(0xFF3D, "NONE"));
    say(DOS_0(0xFF0B));
    DOS_L(0xFF09, "*");
}

static void type_work(void)
{
    static const char codes[] = "1234567890-^\\\b\tqwertyuiop@[\rasdfghjkl;:]zxcvbnm,./_ ";
    int i;

    if (++rounds % 4 || !*keys) return;
    around(inner);
    for (i = 0; codes[i] && codes[i] != *keys; i++) {
    }
    keys++;
    iocs(0x05, i + 2, 0, 0);
}

static void part(void)
{
    static unsigned char buffer[40];
    long i;

    CALL(0x0C, 0xFE, 0);
    keys = "";
    arm(type_work);
    keys = "a";
    note(DOS_0(0xFF08));
    keys = "b";
    note(DOS_0(0xFF07));
    keys = "c";
    note(DOS_0(0xFF01));
    keys = "de\bf\r";
    buffer[0] = 20;
    note(DOS_L(0xFF0A, buffer));
    for (i = 0; i < 6; i++) note(buffer[i]);
    keys = "gh\r";
    note(DOS_LW(0xFF1C, buffer));
    for (i = 0; i < 6; i++) note(buffer[i]);
    disarm();
    report();
}
#endif

#if PART != 3
long trapped(long depth)
{
    return depth;
}
void hooked(void)
{
}
#endif

int main(void)
{
    me = dos(0x51, 0, 0) - 16;
    put("DATA", "0123456789abcdef", 16);
    part();
    /* The table is told where only a supervisor can write. */
    CALL(0x20, 0, 0);
    finish();
}
