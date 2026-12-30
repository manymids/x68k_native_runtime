/* CTRL+C, CTRL+S, CTRL+P and CTRL+N in the calls of the console, for each
   answer of _BREAKCK (T-TSR-001, W6.2). The keys are written into the buffer of
   IOCS, or pressed through _SKEYSET. The same file runs on M0 (--bare --no-ask
   --no-history) and on M3. PART 1 to 5 are the kinds of keys. */
#define MARKER (0x4B455930 + PART) /* KEY0 */
#define TABLE 3000
#include "go.h"

static unsigned char buf[40], file[16];
static const char *const text = "pqr";

static void push(unsigned short word)
{
    unsigned long at = W32(0x814) + 2;

    if (at > 0x81C + 126) {
        at = 0x81C;
    }
    W16(at) = word;
    W32(0x814) = at;
    W16(0x812) = W16(0x812) + 1;
}

static void key(long code)
{
    register long d0 asm("d0") = 5;
    register long d1 asm("d1") = code;

    asm volatile("trap #15" : "+d"(d0), "+d"(d1) : : "d2", "a0", "a1", "cc", "memory");
}

/* Which cells of a row have something in them, for any font. */
static unsigned long cells(int row)
{
    unsigned long out = 0;
    int column, line;

    for (column = 0; column < 16; column++) {
        for (line = 0; line < 16; line++) {
            if (*(volatile unsigned char *)(0xE00000 + (row * 16 + line) * 128 + column)) {
                out |= 1UL << column;
                break;
            }
        }
    }
    return out;
}

/* ^C a; a ^C RETURN; ^S a x; ^N a; a ^S ^C; ^S ^C a; ^C ^C; ^S ^S a; ^S x ^S y
   ^C z; ^P ^P a x. */
static const unsigned short sets[][8] = {
    {0x2C03, 0x1E61, 0x1D0D}, {0x1E61, 0x2C03, 0x1D0D}, {0x1F13, 0x1E61, 0x2B78, 0x1D0D},
    {0x120E, 0x1E61, 0x1D0D}, {0x1E61, 0x1F13, 0x2C03, 0x1D0D}, {0x1F13, 0x2C03, 0x1E61, 0x1D0D},
    {0x2C03, 0x2C03, 0x1D0D}, {0x1F13, 0x1F13, 0x1E61, 0x1D0D}, {0x1F13, 0x2B78, 0x1F13, 0x1579, 0x2C03, 0x2C7A, 0x1D0D},
    {0x1910, 0x1910, 0x1E61, 0x2B78, 0x1D0D}};
static const unsigned char pressed[][7] = {
    {0x71, 0x2C, 0xAC, 0xF1}, {0x61, 0xE1}, {0x70, 0x61, 0xE1, 0xF0}, {0x71, 0x61, 0xE1, 0xF1}};

static void one(int op, const unsigned short *words, int set, int by_key)
{
    long s, i;

    CALL(0x0C, 0xFE);
    buf[0] = 20;
    for (i = 1; i < 40; i++) {
        buf[i] = 0xEE;
    }
    s = CALL(0x20, LONG(0));
    CALL(0x23, 3, 0, 5);
    CALL(0x23, 10, 0);
    CALL(0x20, LONG(s));
    if (by_key) {
        for (i = 0; pressed[set][i]; i++) {
            key(pressed[set][i]);
        }
        key(0x1E); key(0x9E); key(0x1D); key(0x9D);
    } else {
        s = CALL(0x20, LONG(0));
        for (i = 0; sets[set][i]; i++) {
            push(sets[set][i]);
        }
        CALL(0x20, LONG(s));
    }
    go(0xFF00 | op, words);
    s = CALL(0x20, LONG(0));
    note((long)which << 16 | W16(0x812));
    /* With IOCS.X M0 gives the place of the cursor here. */
    note(which == 0x99 && (op == 2 || op == 9) ? 0 : seen[0]);
    note(W32(0x974));
    note(cells(5));
    note(cells(6));
    CALL(0x20, LONG(s));
    /* A line that is broken off: M0 has its characters elsewhere and leaves
       spaces here and there in the buffer, M3 has them in the buffer. */
    note(which == 0x99 ? *(unsigned long *)buf : 0);
    note(which == 0x99 ? *(unsigned long *)(buf + 4) : 0);
    if (which != 0x99) {
        note(sr_seen);
        for (i = 1; i < 14; i++) {
            note(seen[i]);
        }
        note(seen[15] - ret_sp);
        note(W16(0x1C08));
    }
    for (i = 0; i < 5; i++) {
        note(CALL(0x06, 0xFF));
    }
    note(0xBBBB0000 | op);
}

int main(void)
{
    unsigned long b = (unsigned long)buf, p = (unsigned long)text;
    unsigned short a[][7] = {{1}, {2, 0x42}, {6, 0xFF}, {6, 0xFE}, {6, 0x42}, {7}, {8}, {9, p >> 16, p},
        {0x0A, b >> 16, b}, {0x0B}, {0x19}, {0x1B, 0}, {0x1C, b >> 16, b, 0}, {0x1D, 0x43, 1},
        {0x1E, p >> 16, p, 1}, {0x24, 1}, {0x30}, {0x3F, 0, b >> 16, b, 0, 30}, {0x40, 1, p >> 16, p, 0, 3},
        {0x40, 2, p >> 16, p, 0, 2}};
    int how, set, i;

    begin();
    CALL(0x25, 0xFFF1, LONG(onctrl));
#if PART < 5
    for (how = 0; how < 3; how += 2) {
        CALL(0x33, how);
        for (set = PART * 3 - 3; set < PART * 3 && set < sizeof sets / sizeof *sets; set++) {
            for (i = 0; i < sizeof a / sizeof *a; i++) {
                if (sets[set][0] == 0x1910 && a[i][0] != 8) {
                    continue; /* there is no printer, and M0 would wait for it */
                }
                note(0xCC000000 | how << 20 | set << 8 | i);
                one(a[i][0], a[i] + 1, set, 0);
            }
        }
    }
#else
    for (how = 0; how < 3; how++) {
        CALL(0x33, how);
        for (set = 0; set < 4; set++) {
            for (i = 0; i < sizeof a / sizeof *a; i++) {
                note(0xCC000000 | how << 20 | set << 8 | i);
                one(a[i][0], a[i] + 1, set, 1);
            }
        }
    }
#endif
    CALL(0x33, 1);
    CALL(0x20, 0, 0);
    finish();
}
