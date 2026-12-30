/* _B_LOCATE ($23) against the IOCS work it reads and writes.
   The guest writes the work directly between calls. Results are kept in
   memory and printed at the end, because printing moves the cursor. */
#include <x68k/dos.h>

#define W16(address) (*(volatile unsigned short *)(address))
#define W8(address) (*(volatile unsigned char *)(address))

struct row {
    unsigned long d0, position, state;
    unsigned short sr;
};

static struct row rows[16];
static int used;

static void locate(unsigned long d1, unsigned long d2)
{
    struct row *out = &rows[used++];
    unsigned long d0;
    unsigned short sr;

    __asm__ volatile("move.l %2,%%d1\n\t"
                     "move.l %3,%%d2\n\t"
                     "moveq #0x23,%%d0\n\t"
                     ".short 0x003c\n\t" /* ori #$1b,ccr: the call must keep it */
                     ".short 0x001b\n\t"
                     "trap #15\n\t"
                     "move.w %%sr,%1\n\t"
                     "move.l %%d0,%0"
                     : "=m"(d0), "=m"(sr)
                     : "m"(d1), "m"(d2)
                     : "d0", "d1", "d2", "cc", "memory");
    out->d0 = d0;
    out->sr = sr & 0xFF;
    out->position = ((unsigned long)W16(0x974) << 16) | W16(0x976);
    out->state = ((unsigned long)W8(0x992) << 8) | W8(0x993);
}

static void cursor_off(void)
{
    __asm__ volatile("moveq #0x1f,%%d0\n\ttrap #15" : : : "d0", "cc", "memory");
}

static void hex(unsigned long value, int digits)
{
    char text[10];
    int i;

    for (i = 0; i < digits; i++) {
        int digit = (value >> (4 * (digits - 1 - i))) & 15;
        text[i] = digit < 10 ? '0' + digit : 'A' + digit - 10;
    }
    text[digits] = ' ';
    text[digits + 1] = 0;
    _dos_print(text);
}

int main(void)
{
    int i;
    int ssp = _dos_super(0);
    unsigned short column = W16(0x974), line = W16(0x976);
    unsigned short max_column = W16(0x970), max_row = W16(0x972);

    cursor_off();
    locate(10, 5);             /* set */
    locate(0xFFFF, 99);        /* query */
    W16(0x974) = 20;           /* the guest moves the cursor itself */
    W16(0x976) = 7;
    locate(0x1234FFFF, 0);     /* sees 20,7; only the low word of D1 counts */
    locate(3, 4);              /* returns 20,7 and stores 3,4 */
    W16(0x970) = 30;           /* the guest shrinks the limits */
    W16(0x972) = 10;
    locate(31, 5);             /* refused */
    locate(30, 11);            /* refused */
    locate(30, 10);            /* the limit itself is allowed */
    W16(0x970) = max_column;
    W16(0x972) = max_row;
    locate(31, 11);            /* allowed again */
    cursor_off();
    W8(0x993) = 1;             /* locked: the cursor state must not change */
    locate(1, 2);
    W8(0x993) = 0;
    locate(2, 3);              /* unlocked: the call turns the cursor on */
    cursor_off();
    locate(column, line);
    _dos_super(ssp);

    /* Three to a line, so that the text stays above the bottom row. */
    for (i = 0; i < used; i++) {
        hex(rows[i].d0, 8);
        hex(rows[i].position, 8);
        hex(rows[i].state, 4);
        hex(rows[i].sr, 2);
        if (i % 3 == 2) {
            _dos_print("\r\n");
        }
    }
    _dos_print("LOCEND\r\n");
    return 0;
}
