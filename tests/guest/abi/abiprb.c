/* Snapshot registers around the four P1 calls on M0.
   The command name has no underscore: the oracle cannot type one.
   DOS _PRINT pushes the pointer. IOCS puts the number in d0. */
#include <x68k/dos.h>

struct Snap {
    unsigned long d[8];
    unsigned long a[8];
    unsigned short sr;
};

struct Snap before_snap;
struct Snap after_snap;
unsigned long pc_before;
unsigned long pc_after;

static char line[96];

static void put_hex(char *p, unsigned long value, int nibbles)
{
    int i;

    for (i = nibbles - 1; i >= 0; i--) {
        unsigned int n = (value >> (i * 4)) & 0xF;
        *p++ = (char)(n < 10 ? '0' + n : 'A' + (n - 10));
    }
}

static void emit(const char *tag, const struct Snap *snap, unsigned long pc)
{
    int i;

    line[0] = tag[0];
    line[1] = ' ';
    line[2] = 0;
    _dos_print(tag);
    _dos_print(" PC=");
    put_hex(line, pc, 8);
    line[8] = 0;
    _dos_print(line);
    _dos_print(" SR=");
    put_hex(line, snap->sr, 4);
    line[4] = '\r';
    line[5] = '\n';
    line[6] = 0;
    _dos_print(line);

    _dos_print(tag);
    _dos_print(" D");
    for (i = 0; i < 8; i++) {
        line[0] = ' ';
        put_hex(line + 1, snap->d[i], 8);
        line[9] = 0;
        _dos_print(line);
    }
    _dos_print("\r\n");

    _dos_print(tag);
    _dos_print(" A");
    for (i = 0; i < 8; i++) {
        line[0] = ' ';
        put_hex(line + 1, snap->a[i], 8);
        line[9] = 0;
        _dos_print(line);
    }
    _dos_print("\r\n");
}

static const char text[] = "ABI\r\n";

static void probe_print(void)
{
    const char *p = text;

    __asm__ volatile(
        "move.l %[p],%%sp@-\n\t"
        "move.l #1f,pc_before\n\t"
        "movem.l %%d0-%%d7,before_snap\n\t"
        "movem.l %%a0-%%a7,before_snap+32\n\t"
        "move.w %%sr,before_snap+64\n\t"
        "1:\n\t"
        ".short 0xff09\n\t"
        "2:\n\t"
        "move.l #2b,pc_after\n\t"
        "movem.l %%d0-%%d7,after_snap\n\t"
        "movem.l %%a0-%%a7,after_snap+32\n\t"
        "move.w %%sr,after_snap+64\n\t"
        "addq.l #4,%%sp\n\t"
        :
        : [p] "r"(p)
        : "d0", "cc", "memory");
    emit("B PRINT", &before_snap, pc_before);
    emit("A PRINT", &after_snap, pc_after);
}

static void probe_b_putc(void)
{
    __asm__ volatile(
        "moveq #32,%%d0\n\t"
        "moveq #90,%%d1\n\t"
        "move.l #1f,pc_before\n\t"
        "movem.l %%d0-%%d7,before_snap\n\t"
        "movem.l %%a0-%%a7,before_snap+32\n\t"
        "move.w %%sr,before_snap+64\n\t"
        "1:\n\t"
        "trap #15\n\t"
        "2:\n\t"
        "move.l #2b,pc_after\n\t"
        "movem.l %%d0-%%d7,after_snap\n\t"
        "movem.l %%a0-%%a7,after_snap+32\n\t"
        "move.w %%sr,after_snap+64\n\t"
        :
        :
        : "d0", "d1", "cc", "memory");
    emit("B BPUTC", &before_snap, pc_before);
    emit("A BPUTC", &after_snap, pc_after);
}

static void probe_b_print(void)
{
    const char *p = text;

    __asm__ volatile(
        "move.l %[p],%%a1\n\t"
        "moveq #33,%%d0\n\t"
        "move.l #1f,pc_before\n\t"
        "movem.l %%d0-%%d7,before_snap\n\t"
        "movem.l %%a0-%%a7,before_snap+32\n\t"
        "move.w %%sr,before_snap+64\n\t"
        "1:\n\t"
        "trap #15\n\t"
        "2:\n\t"
        "move.l #2b,pc_after\n\t"
        "movem.l %%d0-%%d7,after_snap\n\t"
        "movem.l %%a0-%%a7,after_snap+32\n\t"
        "move.w %%sr,after_snap+64\n\t"
        :
        : [p] "r"(p)
        : "d0", "a1", "cc", "memory");
    emit("B BPRINT", &before_snap, pc_before);
    emit("A BPRINT", &after_snap, pc_after);
}

static void probe_exit(void)
{
    __asm__ volatile(
        "move.l #1f,pc_before\n\t"
        "movem.l %%d0-%%d7,before_snap\n\t"
        "movem.l %%a0-%%a7,before_snap+32\n\t"
        "move.w %%sr,before_snap+64\n\t"
        :
        :
        : "memory");
    emit("B EXIT", &before_snap, pc_before);
    __asm__ volatile(
        "movem.l before_snap,%%d0-%%d7\n\t"
        "movem.l before_snap+32,%%a0-%%a7\n\t"
        "move.w before_snap+64,%%ccr\n\t"
        "1:\n\t"
        ".short 0xff00\n\t"
        :
        :
        : "d0", "cc", "memory");
}

int main(void)
{
    _dos_print("ABI-BEGIN\r\n");
    probe_print();
    probe_b_putc();
    probe_b_print();
    probe_exit();
    return 0;
}
