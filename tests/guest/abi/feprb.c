/* W2.3: ask FLOAT 2.03 on M0 for D0, D1 and SR.
   Integer calls use D0 and D1. Float calls use D0 and D1.
   Double calls use D0:D1 and D2:D3. CCR is cleared before each call. */
#include <x68k/dos.h>

static char out[4096];
static int used;

static void add(const char *text)
{
    while (*text && used < (int)sizeof(out) - 1) {
        out[used++] = *text++;
    }
}

static void add_hex(unsigned long value, int nibbles)
{
    int i;

    for (i = nibbles - 1; i >= 0; i--) {
        unsigned int n = (value >> (i * 4)) & 0xF;
        char digit = (char)(n < 10 ? '0' + n : 'A' + (n - 10));
        if (used < (int)sizeof(out) - 1) {
            out[used++] = digit;
        }
    }
}

static void emit(const char *tag, unsigned long d0, unsigned long d1, unsigned short sr)
{
    add(tag);
    add(" ");
    add_hex(d0, 8);
    add(" ");
    add_hex(d1, 8);
    add(" ");
    add_hex(sr, 4);
    add("\r\n");
}

#define FE2(OP, in0, in1, tag)                                                \
    do {                                                                      \
        unsigned long _a = (in0), _b = (in1), _o0, _o1;                      \
        unsigned short _sr;                                                   \
        __asm__ volatile("move.l %3,%%d0\n\t"                                \
                         "move.l %4,%%d1\n\t"                                 \
                         ".short 0x023c\n\t"                                  \
                         ".short 0x0000\n\t"                                  \
                         ".short " #OP "\n\t"                                 \
                         "move.w %%sr,%2\n\t"                                 \
                         "move.l %%d0,%0\n\t"                                 \
                         "move.l %%d1,%1\n\t"                                 \
                         : "=m"(_o0), "=m"(_o1), "=m"(_sr)                    \
                         : "m"(_a), "m"(_b)                                   \
                         : "d0", "d1", "cc", "memory");                       \
        emit(tag, _o0, _o1, _sr);                                             \
    } while (0)

#define FE4(OP, a0, a1, b0, b1, tag)                                          \
    do {                                                                      \
        unsigned long _a0 = (a0), _a1 = (a1), _b0 = (b0), _b1 = (b1);        \
        unsigned long _o0, _o1;                                               \
        unsigned short _sr;                                                   \
        __asm__ volatile("move.l %3,%%d0\n\t"                                \
                         "move.l %4,%%d1\n\t"                                 \
                         "move.l %5,%%d2\n\t"                                 \
                         "move.l %6,%%d3\n\t"                                 \
                         ".short 0x023c\n\t"                                  \
                         ".short 0x0000\n\t"                                  \
                         ".short " #OP "\n\t"                                 \
                         "move.w %%sr,%2\n\t"                                 \
                         "move.l %%d0,%0\n\t"                                 \
                         "move.l %%d1,%1\n\t"                                 \
                         : "=m"(_o0), "=m"(_o1), "=m"(_sr)                    \
                         : "m"(_a0), "m"(_a1), "m"(_b0), "m"(_b1)             \
                         : "d0", "d1", "d2", "d3", "cc", "memory");           \
        emit(tag, _o0, _o1, _sr);                                             \
    } while (0)

int main(void)
{
    add("FE-BEGIN\r\n");

    FE2(0xfe00, 12345UL, (unsigned long)-678L, "LMUL");
    FE2(0xfe00, 0UL, (unsigned long)-1L, "LMU0");
    FE2(0xfe00, (unsigned long)-1L, (unsigned long)-1L, "LMU1");
    FE2(0xfe01, (unsigned long)-100L, 7UL, "LDIV");
    FE2(0xfe01, 100UL, 0UL, "LDV0");
    FE2(0xfe01, 0x80000000UL, (unsigned long)-1L, "LDVO");
    FE2(0xfe02, (unsigned long)-100L, 7UL, "LMOD");
    FE2(0xfe02, 5UL, 0UL, "LMD0");
    FE2(0xfe04, 0xFFFFFFFFUL, 2UL, "UMUL");
    FE2(0xfe05, 100UL, 3UL, "UDIV");
    FE2(0xfe05, 1UL, 0UL, "UDV0");
    FE2(0xfe06, 100UL, 3UL, "UMOD");
    FE2(0xfe06, 1UL, 0UL, "UMD0");
    FE2(0xfe08, 0x10000UL, 0x10000UL, "IMUL");
    FE2(0xfe09, 100UL, 7UL, "IDIV");
    FE2(0xfe09, 100UL, 0UL, "IDV0");

    FE2(0xfe1c, 0UL, 0UL, "LTF0");
    FE2(0xfe1c, 1UL, 0UL, "LTF1");
    FE2(0xfe1c, (unsigned long)-1L, 0UL, "LTFM");
    FE2(0xfe1c, 12345UL, 0UL, "LTFN");
    FE2(0xfe1d, 0x3F800000UL, 0UL, "FTL1");
    FE2(0xfe1d, 0xBF800000UL, 0UL, "FTLM");
    FE2(0xfe1d, 0x00000000UL, 0UL, "FTLZ");
    FE2(0xfe1d, 0x80000000UL, 0UL, "FTLN");
    FE2(0xfe1d, 0x7F800000UL, 0UL, "FTLI");
    FE2(0xfe1d, 0x7FC00000UL, 0UL, "FTLQ");
    FE2(0xfe1a, 0UL, 0UL, "LTD0");
    FE2(0xfe1a, 1UL, 0UL, "LTD1");
    FE2(0xfe1a, (unsigned long)-1L, 0UL, "LTDM");
    FE4(0xfe1b, 0x3FF00000UL, 0UL, 0UL, 0UL, "DTL1");
    FE2(0xfe1e, 0x3F800000UL, 0UL, "FTOD");
    FE2(0xfe1e, 0x80000000UL, 0UL, "FTOZ");
    FE2(0xfe1e, 0x7FC00000UL, 0UL, "FTOQ");
    FE4(0xfe1f, 0x3FF00000UL, 0UL, 0UL, 0UL, "DTOF");
    FE4(0xfe1f, 0x7FF80000UL, 0UL, 0UL, 0UL, "DTOQ");

    FE2(0xfe5b, 0x3F800000UL, 0x40000000UL, "FADD");
    FE2(0xfe5b, 0x00000000UL, 0x80000000UL, "FADZ");
    FE2(0xfe5b, 0x7F800000UL, 0xFF800000UL, "FADI");
    FE2(0xfe5b, 0x7FC00000UL, 0x3F800000UL, "FADQ");
    FE2(0xfe5c, 0x3F800000UL, 0x40000000UL, "FSUB");
    FE2(0xfe5d, 0x3FC00000UL, 0x40000000UL, "FMUL");
    FE2(0xfe5e, 0x3F800000UL, 0x40000000UL, "FDIV");
    FE2(0xfe5e, 0x3F800000UL, 0x00000000UL, "FDV0");
    FE2(0xfe5e, 0x3F800000UL, 0x80000000UL, "FDVN");
    FE2(0xfe59, 0x3F800000UL, 0x40000000UL, "FCMP");
    FE2(0xfe59, 0x3F800000UL, 0x3F800000UL, "FCME");
    FE2(0xfe59, 0x00000000UL, 0x80000000UL, "FCMZ");
    FE2(0xfe59, 0x7FC00000UL, 0x3F800000UL, "FCMQ");
    FE2(0xfe59, 0x7F800000UL, 0x7F800000UL, "FCMI");

    FE4(0xfe2b, 0x3FF00000UL, 0UL, 0x40000000UL, 0UL, "DADD");
    FE4(0xfe2b, 0UL, 0UL, 0x80000000UL, 0UL, "DADZ");
    FE4(0xfe2e, 0x3FF00000UL, 0UL, 0UL, 0UL, "DDV0");
    FE4(0xfe29, 0UL, 0UL, 0x80000000UL, 0UL, "DCMZ");
    FE4(0xfe29, 0x7FF80000UL, 0UL, 0x3FF00000UL, 0UL, "DCMQ");

    add("FE-END\r\n");
    {
        int fd = _dos_create("feout.txt", 0x20);
        if (fd >= 0) {
            _dos_write(fd, out, used);
            _dos_close(fd);
            _dos_print("FE-WROTE\r\n");
        } else {
            _dos_print("FE-NOFILE\r\n");
        }
    }
    return 0;
}
