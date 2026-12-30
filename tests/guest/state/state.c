/* What the guest writes into the work of the OS and of IOCS itself, and what
   the next call makes of it (T-STATE-001, IOCS-003). The same file runs on M0,
   without the Japanese input program, and on M3. $FE4 holds the address of
   the table, $FE8 its length, and $FE0 gets `STAT`. */
#define MARKER 0x53544154
#define TABLE 4000
#include "../exec/common.h"

#define W16(address) (*(volatile unsigned short *)(address))
#define COUNT 0x812
#define NEWEST 0x814
#define OLDEST 0x818
#define BUFFER 0x81C
#define LAST (BUFFER + 126)

static long iocs(long number, long value)
{
    register long d0 asm("d0") = number;
    register long d1 asm("d1") = value;

    asm volatile("trap #15" : "+d"(d0), "+d"(d1) : : "d2", "a0", "a1", "a2", "cc", "memory");
    return d0;
}

static void mark(int step)
{
    note(0x53540000 + step);
}

/* Put a key in the buffer as the keyboard interrupt would. */
static void push(unsigned short word)
{
    unsigned long at = W32(NEWEST) + 2;

    if (at > LAST) {
        at = BUFFER;
    }
    W16(at) = word;
    W32(NEWEST) = at;
    W16(COUNT) = W16(COUNT) + 1;
}

/* What the buffer is now. */
static void buffer(void)
{
    note(W16(COUNT));
    note(W32(NEWEST) - BUFFER);
    note(W32(OLDEST) - BUFFER);
}

static void empty(void)
{
    while (iocs(1, 0)) {
        iocs(0, 0);
    }
}

/* Where the cursor was at the start: the line differs with what was shown. */
static long start;

static long place(unsigned long address)
{
    return address ? (long)(address - me) : -1;
}

/* "No room", with the largest size from the program's block to the end. What
   is below the program differs with the drivers. */
static long room(unsigned long answer)
{
    return (long)(answer & 0xFF000000) + (long)((answer & 0xFFFFFF) - (W32(0x1C00) - me));
}

/* The chain from the program's block, as places from it. */
static void chain(void)
{
    unsigned long at = me;
    int n;

    for (n = 0; at && n < 12; n++) {
        note(place(at));
        note(place(W32(at + 8)));
        note(W32(at + 4) == me ? 1 : W32(at + 4) ? 2 : 0);
        at = W32(at + 12);
    }
    note(0x454E44);
}

int main(void)
{
    static unsigned char line[16];
    unsigned long a, b, c, saved;
    long r;
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    me = dos(0x51, 0, 0) - 16;
    start = iocs(0x23, -1) & 0xFFFF;
    empty();

    /* Keys that the guest puts in itself, taken by IOCS and by DOS in turn:
       there is one buffer. */
    mark(1);
    buffer();
    push(0x1E61);
    push(0x2E62);
    buffer();
    note(iocs(1, 0));                             /* _B_KEYSNS */
    note(dos(0x0B, 0, 0));                        /* _KEYSNS */
    note(CALL(0x06, 0xFE));                       /* _INPOUT: a look */
    buffer();
    note(dos(0x07, 0, 0));                        /* _INKEY */
    buffer();
    note(iocs(0, 0));                             /* _B_KEYINP */
    buffer();
    note(dos(0x0B, 0, 0));
    note(CALL(0x06, 0xFE));
    note(CALL(0x06, 0xFF));

    mark(2);
    push(0x2C63);
    note(dos(0x01, 0, 0));                        /* _GETCHAR, with an echo */
    note(iocs(0x23, -1) - start);                         /* where the echo went */
    push(0x2064);
    note(CALL(0x06, 0xFF));                       /* _INPOUT: a key, no wait */
    push(0x3C00);                                 /* the cursor up */
    note(dos(0x07, 0, 0));
    note(dos(0x0B, 0, 0));
    push(0x6300);                                 /* F1 */
    note(dos(0x01, 0, 0));
    note(dos(0x07, 0, 0));
    note(iocs(0x23, -1) - start);
    push(0x3D00);
    note(CALL(0x06, 0xFF));
    note(CALL(0x06, 0xFF));
    buffer();

    /* Words of the buffer that are no character, and an output. */
    push(0x7000);                                 /* SHIFT down */
    note(dos(0x0B, 0, 0));
    note(CALL(0x06, 0xFE));
    buffer();
    push(0x7000);
    push(0x1E61);
    note(dos(0x0B, 0, 0));
    note(CALL(0x06, 0xFE));
    note(CALL(0x06, 0xFF));
    buffer();
    note(CALL(0x06, 'Z'));
    note(iocs(0x23, -1) - start);
    push(0x6300);                                 /* F1: two characters */
    note(CALL(0x06, 0xFE));
    note(CALL(0x06, 0xFE));
    note(dos(0x0B, 0, 0));
    note(CALL(0x06, 0xFF));
    note(CALL(0x06, 0xFE));
    note(CALL(0x06, 0xFF));
    note(CALL(0x06, 0xFF));
    buffer();

    /* A line from keys the guest put in. */
    mark(3);
    push(0x0231);
    push(0x0332);
    push(0x0F08);                                 /* back space */
    push(0x0433);
    push(0x1D0D);
    for (i = 0; i < 16; i++) {
        line[i] = 0xAA;
    }
    line[0] = 10;
    note(CALL(0x0A, LONG(line)));                 /* _GETS */
    for (i = 0; i < 8; i += 4) {
        note(*(long *)(line + i));
    }
    note(iocs(0x23, -1) - start);
    buffer();

    /* The buffer moved by the guest: its places, a wrap at the end, and
       keys that the count says are gone. */
    mark(4);
    W32(NEWEST) = LAST - 2;
    W32(OLDEST) = LAST - 2;
    W16(COUNT) = 0;
    push(0x1E41);
    push(0x2E42);
    push(0x2C43);
    buffer();
    note(dos(0x08, 0, 0));
    note(iocs(0, 0));
    note(CALL(0x06, 0xFF));
    buffer();
    push(0x1E61);
    push(0x2E62);
    W16(COUNT) = 1;
    note(dos(0x0B, 0, 0));
    note(dos(0x08, 0, 0));
    note(dos(0x0B, 0, 0));
    note(CALL(0x06, 0xFF));
    buffer();
    W16(COUNT) = 1;                               /* a key that was there before */
    note(dos(0x08, 0, 0));
    buffer();

    /* _KFLUSH, then each call it names. The keys before are gone; those that
       come after it waits are the host's: Q, then RETURN, then Q and RETURN. */
    mark(5);
    push(0x1E61);
    push(0x2E62);
    note(CALL(0x0C, 6, 0xFF));
    note(CALL(0x0C, 6, 0xFE));
    buffer();
    for (i = 0; i < 3; i++) {
        static const short modes[] = {1, 7, 10};

        push(0x1E61);
        push(0x2E62);
        line[0] = 10;
        line[1] = 0;
        W32(0xFEC) = 2 + 2 * i + 2 * (i == 2);
        if (modes[i] == 10) {
            note(CALL(0x0C, 10, LONG(line)));
            note(*(long *)line);
        } else {
            note(CALL(0x0C, modes[i]));
        }
        note(iocs(0x23, -1) - start);
        buffer();
        empty();
    }
    push(0x1E61);
    note(CALL(0x0C, 0));
    note(CALL(0x0C, 99));
    buffer();
    empty();

    /* Headers of memory blocks that the guest writes. */
    mark(6);
    a = CALL(0x48, LONG(0x200L)) - 16;
    b = CALL(0x48, LONG(0x200L)) - 16;
    c = CALL(0x48, LONG(0x200L)) - 16;
    chain();
    W32(a + 8) = W32(a + 8) - 0x100;              /* smaller by its end */
    note(place(CALL(0x48, LONG(0x40L))));
    W32(a + 12) = c;                              /* b out of the chain */
    W32(c) = a;
    chain();
    note(place(CALL(0x48, LONG(0x100L))));
    note(place(CALL(0x48, LONG(0x300L))));
    note(CALL(0x49, LONG(b + 16)));               /* no longer a block */
    W32(c + 4) = 0;                               /* nobody's */
    note(CALL(0x49, LONG(0L)));                   /* the program's blocks */
    chain();
    note(CALL(0x4A, LONG(c + 16), LONG(0x100L)));
    note(CALL(0x49, LONG(c + 16)));
    chain();

    /* The end of memory, as the guest writes it. */
    mark(7);
    saved = W32(0x1C00);
    note(room(CALL(0x48, LONG(0xFFFFFFL))));
    W32(0x1C00) = saved - 0x10000;
    note(room(CALL(0x48, LONG(0xFFFFFFL))));
    r = CALL(0x48, LONG(0x200L));
    note(place(r));
    W32(0x1C00) = saved;
    note(room(CALL(0x48, LONG(0xFFFFFFL))));
    note(CALL(0x49, LONG(r)));

    /* The program's own block and process, as the guest writes them. */
    mark(8);
    {
        static unsigned char env[32] = {0, 0, 0, 32, 'V', '=', 'm', 'i', 'n', 'e', 0, 0};

        saved = W32(me + 0x10);
        W32(me + 0x10) = (unsigned long)env;
        note(CALL(0x53, LONG("V"), LONG(0L), LONG(line)));
        note(*(long *)line);
        W32(me + 0x10) = saved;
        note(CALL(0x53, LONG("V"), LONG(0L), LONG(line)));
    }
    note(CALL(0x4A, LONG(me + 16), LONG(W32(me + 8) - me - 16 + 0x100)));
    W32(me + 8) = W32(me + 8) + 0x40;
    note(place(W32(me + 8)));
    note(CALL(0x4A, LONG(me + 16), LONG(W32(me + 8) - me - 16)));
    note(place(CALL(0x48, LONG(0x10L))));
    chain();
    finish();
    return 0;
}
