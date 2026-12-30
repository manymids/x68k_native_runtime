/* What the EXEC guests share: DOS calls, the table, the child's file. */
#ifndef MARKER
#define MARKER 0x45584543 /* EXEC */
#endif
#define W32(address) (*(volatile unsigned long *)(address))

#ifndef TABLE
#define TABLE 2000
#endif
static unsigned long table[TABLE];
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
    unsigned short words[10];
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

extern void exec_call(const void *args, long bytes);
extern unsigned char child_x[], child_end[];
extern long regs[16];
extern unsigned long before;

static unsigned long me;
static long mailbox[100];

static void exec(int mode, const void *name, const void *cmd, const void *env)
{
    unsigned short a[7];

    a[0] = mode;
    a[1] = (unsigned long)name >> 16;
    a[2] = (unsigned long)name;
    a[3] = (unsigned long)cmd >> 16;
    a[4] = (unsigned long)cmd;
    a[5] = (unsigned long)env >> 16;
    a[6] = (unsigned long)env;
    W32(0xFF0) = (unsigned long)mailbox;
    exec_call(a, 14);
}

static void put(const char *name, const void *bytes, long count)
{
    long h = CALL(0x3C, LONG(name), 0x20);

    CALL(0x40, h, LONG(bytes), LONG(count));
    CALL(0x3E, h);
}

/* A folder with the child and a file that stays open as handle 5. */
static void setup(void)
{
    me = dos(0x51, 0, 0) - 16;
    CALL(0x0E, 2);
    CALL(0x39, LONG("\\XNRE"));
    CALL(0x3B, LONG("\\XNRE"));
    CALL(0x39, LONG("SUB"));
    put("CHILD.X", child_x, child_end - child_x);
    put("DATA", "0123456789abcdef", 16);
    note(CALL(0x3D, LONG("DATA"), 0));
}

static void finish(void)
{
    W32(0xfe4) = (unsigned long)table;
    W32(0xfe8) = (unsigned long)next - (unsigned long)table;
    W32(0xfe0) = MARKER;
    for (;;) {
    }
}
