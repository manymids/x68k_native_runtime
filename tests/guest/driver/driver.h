/* Find a driver of logger.S and show what it was asked. */
#define W16(address) (*(volatile unsigned short *)(address))

static unsigned char *header;
static long seen_requests;
static unsigned long low, high; /* the guest's own memory, told apart from others */
extern char _start[], end[];

static long super(void)
{
    return CALL(0x20, LONG(0));
}

/* The list of devices starts with NUL, in what is below the programs. */
static void find(const char *name)
{
    long s = super(), i;
    unsigned char *at;
    static const unsigned char nul[] = "NUL     ";

    for (at = (unsigned char *)0x6800; at < (unsigned char *)0x20000; at += 2) {
        for (i = 0; i < 8 && at[i + 14] == nul[i]; i++) {
        }
        if (i == 8 && W16(at + 4) & 0x8000) {
            break;
        }
    }
    note(W16(at + 4));
    note(*(long *)(at + 6) != 0);
    /* the last of a name: Human68k has an AUX of its own before */
    for (header = 0; *(long *)at != -1;) {
        at = *(unsigned char **)at;
        for (i = 1; i < 8 && at[i + 14] == (unsigned char)name[i]; i++) {
        }
        if (i == 8) {
            header = at;
        }
    }
    note(header != 0);
    CALL(0x20, LONG(s));
}

/* An address as what it is in. */
static long where(unsigned long v)
{
    unsigned long h = (unsigned long)header, size = 0x18000;

    if (v >= h && v < h + size) return 0xD0000000 + (v - h);
    if (v >= (unsigned long)_start && v < (unsigned long)table) return 0xA0000000 + (v - (unsigned long)_start);
    return v;
}

static unsigned char buffer[2048] __attribute__((aligned(4)));

/* What a request means, without what is left in it of others: the lengths, the
   command, the address when it is in `buffer`, and how much. */
static void show_one(long number)
{
    unsigned char *in = *(unsigned char **)(header + 22) + number * 64;
    unsigned long at = *(unsigned long *)(in + 14) - (unsigned long)buffer;
    int command = in[2], moves = command == 3 || command == 4 || command == 8 || command == 12;

    note((unsigned long)in[0] << 24 | command << 16 | in[35] << 8 | in[36]);
    if (moves) {
        note(at < sizeof buffer ? at : -1);
        note(*(long *)(in + 18));
    }
}

static void show_new(void)
{
    long s = super(), count = *(long *)(header + 26);

    note(count - seen_requests);
    while (seen_requests < count) {
        show_one(seen_requests++);
    }
    CALL(0x20, LONG(s));
}

static void begin_log(void)
{
    seen_requests = 0;
    show_new();
}

/* INIT: the packet, its arguments, and where the registers point. */
static void show_init(void)
{
    long s = super(), i;
    unsigned char *packet = *(unsigned char **)(header + 22);
    long *regs = (long *)(header + 34);

    note(W16(header + 4));
    note(*(long *)(header + 14));
    note(*(long *)(header + 18));
    note(*(long *)(header + 162) & 0xE000E000); /* the mode, not the flags */
    note((long)packet[0] << 24 | packet[2] << 16 | packet[3] << 8 | packet[4]);
    note(*(long *)(packet + 14) - (long)header);
    note(packet[22]);
    /* the arguments up to the empty one, and nothing of what is behind */
    for (i = 0; header[166 + i] || header[167 + i]; i++) {
        note(header[166 + i]);
    }
    note(regs[9] == (long)header); /* A1 */
    note(regs[12] - (long)header == *(long *)(header + 10) - (long)header); /* A4 */
    note(regs[13] == ((long *)(header + 98))[13]); /* A5 in both */
    CALL(0x20, LONG(s));
}

static void ready(int is)
{
    long s = super();

    W16(header + 262) = is;
    CALL(0x20, LONG(s));
}

/* The next request of this command answers with an error. */
static void refuse(int command, int error)
{
    long s = super();

    W16(header + 30) = error;
    W16(header + 32) = command;
    CALL(0x20, LONG(s));
}

#define step(number, call) \
    do { \
        long d0 = (call); \
        note(0x53540000 | (number)); \
        note(d0); \
        show_new(); \
        W32(0xFE4) = (unsigned long)table; /* to see how far it came */ \
        W32(0xFE8) = (unsigned long)next - (unsigned long)table; \
    } while (0)
