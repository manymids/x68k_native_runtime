/* Keys, mouse and clock through the IOCS. The same file runs on M0 and on M3.
   First come the parts that need nobody outside: `_SKEYSET` gives the key
   interrupt's own routine any key number, and the mouse cursor is moved by
   calls. Then the guest asks for real events: it writes the number of a line of
   events.txt at $FEC and waits. $FE4 holds the address of the table, $FE8 its
   length, and $FE0 gets `INPT` at the end.

   $FF0 and $FF4 name a second table for what the oracle cannot judge: its clock
   ignores every write. M0 and M3 are compared with each other for that. */
#include <x68k/dos.h>

#define W8(address) (*(volatile unsigned char *)(address))
#define W16(address) (*(volatile unsigned short *)(address))
#define W32(address) (*(volatile unsigned long *)(address))

struct regs {
    unsigned long d0, d1, d2, d3, d4, a1;
};

static unsigned long table[20000];
static unsigned long *next = table;
static unsigned long own[64];
static unsigned long *mine = own;
static unsigned long seed = 0x13572468;
static struct regs r;
static unsigned char text[32];
static short list[8];
static unsigned short pattern[34];

static void iocs(void)
{
    __asm__ volatile("lea %0,%%a2\n\tmovem.l (%%a2),%%d0-%%d4\n\tmove.l 20(%%a2),%%a1\n\t"
                     "trap #15\n\t"
                     "movem.l %%d0-%%d4,(%%a2)\n\tmove.l %%a1,20(%%a2)"
                     : "+m"(r)
                     :
                     : "d0", "d1", "d2", "d3", "d4", "a0", "a1", "a2", "cc", "memory");
}

static unsigned long call(int function, unsigned long d1, unsigned long d2)
{
    r.d0 = function;
    r.d1 = d1;
    r.d2 = d2;
    iocs();
    return r.d0;
}

static unsigned long call_at(int function, unsigned long d1, void *pointer)
{
    r.a1 = (unsigned long)pointer;
    return call(function, d1, 0);
}

static unsigned long random(void)
{
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    return seed;
}

static unsigned int below(unsigned int limit)
{
    return (unsigned int)((random() >> 8) & 0x7fff) % limit;
}

static void sum(unsigned long from, long words)
{
    unsigned long first = 0, second = 0;

    __asm__ volatile("move.l %2,%%a0\n\tmove.l %3,%%d2\n"
                     "1:\tadd.l (%%a0)+,%0\n\tadd.l %0,%1\n\tsubq.l #1,%%d2\n\tbne.s 1b"
                     : "+d"(first), "+d"(second)
                     : "g"(from), "g"(words)
                     : "d2", "a0", "cc", "memory");
    *next++ = first;
    *next++ = second;
}

static void store_text(void)
{
    int i;

    for (i = 0; i < 24; i += 4) {
        *next++ = *(unsigned long *)(text + i);
    }
    for (i = 0; i < 32; i++) {
        text[i] = 0x55;
    }
}

/* ---- Clock ---- */

static unsigned long some_date(void)
{
    unsigned long year = 1978 + below(105), month = below(14), day = below(33);

    return year << 16 | month << 8 | day;
}

static unsigned long some_time(void)
{
    return (unsigned long)below(25) << 16 | below(62) << 8 | below(62);
}

static void conversions(void)
{
    static const char *const dates[] = {"1999/12/31", "99-1-2", " 2000/2/29", "79/5/5", "80/13/1",
                                        "2079/12/31", "2080/1/1", "1980/1/32", "5", "1980/1/0"};
    static const char *const times[] = {"12:34:56", " 1:2:3", "23:59:59", "24:0:0", "0:60:0", "7", "1:2"};
    int i;

    for (i = 0; i < 120; i++) {
        unsigned long value = some_date();

        *next++ = call(0x50, value, 0);           /* _DATEBCD */
        value |= (unsigned long)below(4) << 28;
        *next++ = call_at(0x5a, value, text);     /* _DATEASC */
        *next++ = r.a1 - (unsigned long)text;
        store_text();
        value = some_time();
        *next++ = call(0x52, value, 0);           /* _TIMEBCD */
        *next++ = call_at(0x5b, value, text);     /* _TIMEASC */
        *next++ = r.a1 - (unsigned long)text;
        store_text();
        value = (unsigned long)below(7) << 24 | (unsigned long)(below(10) << 4 | below(10)) << 16
                | (below(2) << 12 | below(10) << 8) | below(4) << 4 | below(10);
        *next++ = call(0x55, value, 0);           /* _DATEBIN */
        value = (unsigned long)(below(3) << 4 | below(10)) << 16 | below(6) << 12 | below(10) << 8
                | below(6) << 4 | below(10);
        *next++ = call(0x57, value, 0);           /* _TIMEBIN */
    }
    for (i = 0; i < 10; i++) {
        *next++ = call_at(0x58, 0, (void *)dates[i]); /* _DATECNV */
    }
    for (i = 0; i < 7; i++) {
        *next++ = call_at(0x59, 0, (void *)times[i]); /* _TIMECNV */
    }
    for (i = 0; i < 7; i++) {
        *next++ = call_at(0x5c, i, text);         /* _DAYASC */
        *next++ = r.a1 - (unsigned long)text;
        store_text();
    }
}

static void clock(void)
{
    static const unsigned long dates[] = {0x07cf0c1e, 0x07d0021d, 0x07ea0c11, 0x07bc0101};
    unsigned long first, second;
    int i;

    *next++ = call(0x54, 0, 0);
    *mine++ = call(0x56, 0, 0) & 0xfffff000;      /* bit 24 tells 24-hour time */
    for (i = 0; i < 4; i++) {
        first = call(0x50, dates[i], 0);
        *next++ = first;
        *next++ = call(0x51, first, 0);           /* _DATESET */
        first = call(0x52, 0x00161e00 + i * 0x10000 - 0x50000 * (i & 1), 0);
        *next++ = first;
        *next++ = call(0x53, first, 0);           /* _TIMESET */
        *mine++ = call(0x54, 0, 0);               /* _DATEGET */
        *mine++ = call(0x56, 0, 0) & 0xfffffff0;  /* _TIMEGET, less the seconds */
    }

    /* _ONTIME from the work that the timer interrupt counts up. The timer is
       masked, so that only the work decides. */
    W8(0xe88015) &= ~0x20;
    for (i = 0; i < 20; i++) {
        W32(0x9d6) = i < 4 ? i * 1440 - (i > 2) : random() >> 6;
        W16(0x9cc) = 1 + below(6000);
        *next++ = call(0x7f, 0, 0);
        *next++ = r.d1;
    }
    W32(0x9d6) = 0;
    W8(0xe88015) |= 0x20;

    /* It has to run by itself, forwards. */
    first = call(0x7f, 0, 0);
    do {
        second = call(0x7f, 0, 0);
    } while (second < first + 20);
    *next++ = second - first < 30;
}

/* ---- Keys from _SKEYSET ---- */

static unsigned long drain(void)
{
    unsigned long last = 0;

    while (call(1, 0, 0)) {                       /* _B_KEYSNS */
        *next++ = r.d0;
        *next++ = last = call(0, 0, 0);           /* _B_KEYINP */
    }
    return last;
}

static void key(unsigned int code)
{
    call(5, code, 0);                             /* _SKEYSET */
}

static void keys(void)
{
    int i, lock, code;

    for (i = 0; i < 24; i++) {
        *next++ = call(3, i < 8 ? 1 << i : below(256), 0) & 0; /* _KEY_INIT */
        *next++ = W16(0x810);
        *next++ = W16(0x812);
        *next++ = call(2, 0, 0);                  /* _B_SFTSNS */
    }
    /* Every key under each lock and each shift. COPY and BREAK call the
       system, and so does Ctrl with C. $6D opens the ROM's calculator, which
       takes the next keys for itself. */
    for (lock = 0; lock < 8; lock++) {
        call(3, lock < 7 ? 1 << lock : 0, 0);
        for (i = 0; i < 3; i++) {
            if (i) {
                key(0x6f + i);
            }
            for (code = 1; code < 0x70; code++) {
                if ((code >= 0x5a && code <= 0x62) || code == 0x6d || (i == 2 && code == 0x2c)) {
                    continue;
                }
                key(code);
                key(code | 0x80);
                drain();
            }
            if (i) {
                key(0xef + i);
            }
        }
    }
    call(3, 0, 0);
    for (i = 0; i < 1500; i++) {
        switch (below(12)) {
        case 0:
            code = 0x70 + below(2);
            break;
        case 1:
            code = 0x5a + below(7);
            break;
        default:
            code = below(0x5a);
        }
        if (code == 0x2c || code == 0) {
            code = 0x10;
        }
        key(code | (below(3) ? 0 : 0x80));
        if (i % 7 == 0) {
            *next++ = call(2, 0, 0);
            *next++ = call(4, below(15), 0);      /* _BITSNS */
        }
        if (i % 13 == 0) {
            drain();
        }
        if (i % 200 == 199) {
            while (W16(0x812) < 64) {
                key(1 + below(0x30));
            }
            key(0x11);                            /* one too many */
            *next++ = W16(0x812);
            drain();
        }
    }
    for (i = 0; i < 40; i++) {
        *next++ = call(0x0d, below(9), below(2)); /* _LEDMOD */
        *next++ = W16(0x810);
    }
    for (i = 0; i < 12; i++) {
        *next++ = call(0x0e, 0, i & 1 ? 0xff : below(4)); /* _TGUSEMD */
        *next++ = W8(0x9dc);
    }
    call(0x0e, 0, 0);

    /* The buffer and the state are the guest's own memory. */
    call(3, 0, 0);
    W16(0x81e) = 0x1e41;
    W16(0x820) = 0x2e42;
    W32(0x818) = 0x81c;
    W32(0x814) = 0x820;
    W16(0x812) = 2;
    drain();
    W8(0x803) = 0xa5;
    *next++ = call(4, 3, 0);
    W8(0x803) = 0;
    W32(0x818) = W32(0x814) = 0x89a;              /* across the end */
    key(0x1e);
    key(0x2e);
    key(0x2d);
    *next++ = W32(0x814);
    drain();
    *next++ = W32(0x818);
    call(3, 0, 0);
}

/* ---- Mouse cursor by calls ---- */

static void sum_cursor(void)
{
    sum(0xe40000, 0x10000);
}

static void mouse(void)
{
    int i, j;

    call(0x7d, 0, 0);                             /* _SKEY_MOD: not the soft keyboard */
    *next++ = call(0x70, 0, 0) & 0;               /* _MS_INIT */
    W8(0xe88015) &= ~0x20;                        /* no packets for now */
    sum(0xa7a, 3);
    *next++ = W16(0xa86);
    sum(0xa9a, 2);
    sum_cursor();
    /* The ROM's own shapes are its artwork, so each gets another first. */
    pattern[0] = 3;
    pattern[1] = 5;
    for (j = 2; j < 34; j++) {
        pattern[j] = random() >> 9;
    }
    for (i = 0; i < 16; i++) {
        call_at(0x7a, i, pattern);
    }
    call(0x7b, 0, 0);
    for (i = 0; i < 80; i++) {
        unsigned long place = (unsigned long)below(800) << 16 | below(560);
        unsigned long corner = (unsigned long)below(1100) << 16 | below(1060);

        switch (below(9)) {
        case 0:
        case 1:
            call(0x71, 0, 0);                     /* _MS_CURON */
            break;
        case 2:
            call(0x72, 0, 0);                     /* _MS_CUROF */
            break;
        case 3:
        case 4:
        case 5:
            *next++ = call(0x76, place, 0);       /* _MS_CURST */
            break;
        case 6:
            place = below(3) ? 0 : place >> 2 & 0x00ff00ff;
            *next++ = call(0x77, place, corner);  /* _MS_LIMIT */
            break;
        case 7:
            pattern[0] = below(18);
            pattern[1] = below(18);
            for (j = 2; j < 34; j++) {
                pattern[j] = random() >> 9;
            }
            j = below(17);
            r.a1 = (unsigned long)pattern;
            call(0x7a, j, 0);                     /* _MS_PATST */
            break;
        default:
            if (below(2)) {
                call(0x7b, below(18), 0);         /* _MS_SEL */
            } else {
                for (j = 0; j < 5; j++) {
                    list[j] = below(16);
                }
                list[1 + below(5)] = -1;
                list[5] = -1;
                call_at(0x7c, 0, list);           /* _MS_SEL2 */
            }
        }
        *next++ = call(0x73, 0, 0);               /* _MS_STAT */
        *next++ = call(0x75, 0, 0);               /* _MS_CURGT */
        *next++ = call(0x74, 0, 0);               /* _MS_GETDT */
        sum_cursor();
    }
    call(0x72, 0, 0);
    call(0x7b, 2, 0);
    call(0x77, 0, 0x02ff01ff);
    call(0x76, 0x01000080, 0);
    call(0x71, 0, 0);
    sum_cursor();
    W8(0xe88015) |= 0x20;
}

/* ---- Events from outside ---- */

static void ask(void)
{
    W32(0xfec)++;
}

static void settle(void)
{
    unsigned long until = call(0x7f, 0, 0) + 25;

    while (call(0x7f, 0, 0) < until) {
    }
}

/* Stands in front of the key interrupt. */
static volatile unsigned long hooked;
static unsigned long old;

__asm__("hook:\n\taddq.l #1,hooked\n\tmove.l old,-(%sp)\n\trts\n");
extern void hook(void);

static void events(void)
{
    int i;

    old = W32(0x130);
    W32(0x130) = (unsigned long)hook;
    for (i = 0; i < 6; i++) {
        ask();
        if (i == 1) {                             /* Shift goes down first */
            while (!(call(2, 0, 0) & 1)) {
            }
            ask();
        }
        do {
            *next++ = call(0, 0, 0);              /* waits for the key */
        } while ((r.d0 & 0x7f00) == 0x7000);      /* but not for Shift */
        if (i == 5) {
            *next++ = hooked;
            W32(0x130) = old;
            break;
        }
        *next++ = call(2, 0, 0);
        ask();
        do {
            for (r.d4 = 0; r.d4 < 15 && !W8(0x800 + r.d4); r.d4++) {
            }
        } while (i != 1 && r.d4 < 14);
        settle();
        if (i == 1) {
            ask();
            while (call(2, 0, 0) & 1) {
            }
        }
        *next++ = call(1, 0, 0);
        if (i == 4) {
            int j;

            for (j = 0; j < 9; j++) {
                ask();
                settle();
                *next++ = call(0x75, 0, 0);
                *next++ = call(0x74, 0, 0) & 0xffff;
                *next++ = call(0x78, j & 1 ? 1 : 0, 3); /* _MS_OFFTM */
                *next++ = call(0x79, j & 1 ? 1 : 0, 3); /* _MS_ONTM */
                sum_cursor();
            }
        }
    }
}

int main(void)
{
    W32(0xfec) = 0;
    call(0x1f, 0, 0);
    store_text();
    conversions();
    clock();
    keys();
    mouse();
    events();
    call(0x72, 0, 0);

    W32(0xfe4) = (unsigned long)table;
    W32(0xfe8) = (unsigned long)next - (unsigned long)table;
    W32(0xff0) = (unsigned long)own;
    W32(0xff4) = (unsigned long)mine - (unsigned long)own;
    W32(0xfe0) = 0x494e5054;
    for (;;) {
    }
}
