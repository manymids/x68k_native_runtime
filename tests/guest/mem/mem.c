/* Memory blocks through Human68k's DOS calls (T-DOS-004). The same file runs
   on M0 and on M3. Each result goes to a table: $FE4 holds its address, $FE8
   its length, and $FE0 gets `MEM0` at the end.

   Addresses differ between M0 and M3, so the table keeps them relative: to
   the program's own block, or to the end of memory. A walk of the chain
   records, from the program's own block on, each block's place, size and
   owner. */

#define W32(address) (*(volatile unsigned long *)(address))

static unsigned long table[2000];
static unsigned long *next = table;
static unsigned short code[2] = {0, 0x4ED2}; /* the call, then jmp (a2) */

static long dos(int opcode, const void *args, int bytes)
{
    long d0;

    code[0] = 0xFF00 | opcode;
    __asm__ volatile("move.l %%sp,%%a3\n\t"
                     "sub.l %2,%%sp\n\t"
                     "move.l %%sp,%%a0\n\t"
                     "move.l %1,%%a1\n\t"
                     "move.l %2,%%d1\n\t"
                     "bra.s 2f\n"
                     "1:\tmove.b (%%a1)+,(%%a0)+\n"
                     "2:\tdbra %%d1,1b\n\t"
                     "lea 3f,%%a2\n\t"
                     "jmp (%3)\n"
                     "3:\tmove.l %%a3,%%sp\n\t"
                     "move.l %%d0,%0"
                     : "=d"(d0)
                     : "a"(args), "d"((long)bytes), "a"(code)
                     : "d0", "d1", "d2", "a0", "a1", "a2", "a3", "cc", "memory");
    return d0;
}

static long call(int op, const unsigned long *values, int count)
{
    unsigned short words[8];
    int i;

    for (i = 0; i < count; i++) {
        words[i] = (unsigned short)values[i];
    }
    return dos(op, words, count * 2);
}

#define CALL(op, ...) call(op, (unsigned long[]){__VA_ARGS__}, sizeof((unsigned long[]){__VA_ARGS__}) / sizeof(unsigned long))
#define LONG(x) ((unsigned long)(x) >> 16), ((unsigned long)(x) & 0xFFFF)

static void note(long value)
{
    *next++ = value;
}

static unsigned long me;     /* the program's own block */
static unsigned long parent; /* the block of the process that started it */

/* A pointer as the table keeps it: from the program's block. */
static void place(long value)
{
    note(value < 0 ? value : (long)(value - me));
}

/* The largest free room from the program's block to the end of memory. */
static unsigned long largest(void)
{
    unsigned long m = me, best = 0;
    int count = 0;

    while (m && count++ < 40) {
        unsigned long *b = (unsigned long *)m;
        unsigned long from = (b[2] + 15) & ~15UL;
        unsigned long to = b[3] ? b[3] : W32(0x1C00);

        if (to > from && to - from > best) {
            best = to - from;
        }
        m = b[3];
    }
    return best;
}

/* A "no room" answer: $81000000 or $82000000 with the largest size. The size
   is kept as its difference from the largest room the walk finds. */
static void room(long value)
{
    unsigned long kind = (unsigned long)value & 0xFF000000UL;

    note(kind);
    if (kind == 0x81000000UL) {
        note((long)((value & 0x00FFFFFF) + 16 - largest()));
    }
}

/* A block's place: from the program's block, or, nearer the top, from the
   end of memory, which is where it is on both. */
static long at(unsigned long m)
{
    unsigned long top = W32(0x1C00);

    return m - me <= top - m ? (long)(m - me) : (long)(m - top);
}

/* Every block from the program's own to the end. */
static void walk(void)
{
    unsigned long m = me;
    int count = 0;

    while (m && count < 40) {
        unsigned long *b = (unsigned long *)m;
        unsigned long owner = b[1];

        note(at(m));
        note((long)(b[2] - m));
        note(owner == 0 ? 0 : owner == me ? 1 : owner == parent ? 2 : 3);
        /* What is below the program's block belongs to the OS. */
        note(m == me ? 0 : at(b[0]));
        count++;
        if (b[3] == 0) {
            break;
        }
        m = b[3];
    }
    note(0x57414C4B); /* WALK */
}


int main(void)
{
    long a, b, c, d, e, f, g, h;
    unsigned long i;

    me = dos(0x51, 0, 0) - 16;                    /* _GETPDB */
    parent = ((unsigned long *)me)[1];
    note(((unsigned long *)me)[3]);               /* the last block: no next */
    /* Where the OS keeps the running process. */
    for (i = 0x1C00; i < 0x2000; i += 2) {
        if (W32(i) == me || W32(i) == me + 16) {
            note((long)i);
            note(W32(i) - me);
        }
    }
    note(0x4F53574B); /* OSWK */
    walk();

    room(CALL(0x48, LONG(0xFFFFFF)));     /* _MALLOC, ask */
    a = CALL(0x48, LONG(0x1000));
    b = CALL(0x48, LONG(0x2000));
    c = CALL(0x48, LONG(0x10));
    place(a);
    place(b);
    place(c);
    walk();

    note(CALL(0x49, LONG(b)));                    /* _MFREE */
    walk();
    d = CALL(0x48, LONG(0x800));                  /* into the room b left */
    place(d);
    e = CALL(0x48, LONG(0x1801));                 /* too big for the rest of it */
    place(e);
    walk();

    note(CALL(0x4A, LONG(d), LONG(0x1000)));      /* _SETBLOCK, grow into room */
    note(CALL(0x4A, LONG(d), LONG(0x1800)));      /* exactly to the next block */
    room(CALL(0x4A, LONG(d), LONG(0x1801)));
    note(CALL(0x4A, LONG(c), LONG(1)));           /* shrink */
    note(CALL(0x4A, LONG(c), LONG(0)));
    walk();

    f = CALL(0x58, 1, LONG(0x100));               /* _MALLOC2, smallest room */
    place(f);
    g = CALL(0x58, 2, LONG(0x100));               /* from the top */
    note(g < 0 ? g : (long)(g - W32(0x1C00)));
    h = CALL(0x58, 0, LONG(0x100));               /* from the bottom */
    place(h);
    note(CALL(0x58, 3, LONG(0x100)));             /* no such mode */
    walk();

    note(CALL(0x49, LONG(me + 20)));              /* _MFREE of no block */
    note(CALL(0x49, LONG(a)));
    note(CALL(0x49, LONG(a)));                    /* twice */
    note(CALL(0x4A, LONG(a), LONG(0x10)));        /* _SETBLOCK of a freed block */
    place(CALL(0x48, LONG(0)));                   /* nothing */
    room(CALL(0x48, LONG(0x1000000)));
    room(CALL(0x48, LONG(0x7FFFFFFF)));
    walk();

    note(CALL(0x49, LONG(0)));                    /* _MFREE 0: all of the program's */
    walk();
    room(CALL(0x48, LONG(0xFFFFFF)));

    W32(0xfe4) = (unsigned long)table;
    W32(0xfe8) = (unsigned long)next - (unsigned long)table;
    W32(0xfe0) = 0x4d454d30;
    for (;;) {
    }
}
