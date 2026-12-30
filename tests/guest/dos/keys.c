/* What _GETC ($FF08) and _KFLUSH ($FF0C) give for each key (T-DOS-003). The
   guest puts the keys in itself with IOCS _SKEYSET, so that no time is in it.
   The same file runs on M0 and on M3. M0 is without its Japanese input program
   and its line editor (--no-ask --no-history), which take some keys for
   themselves, as M3 has neither. $FE4 holds the address of the table,
   $FE8 its length, and $FE0 gets `KEYS`. */
#define MARKER 0x4B455953
#define TABLE 8000
#include "../exec/common.h"

#define RETURN 0x1D

static void key(int code)
{
    register long d0 asm("d0") = 0x05;
    register long d1 asm("d1") = code;

    asm volatile("trap #15" : "+d"(d0), "+d"(d1) : : "d2", "a0", "a1", "a2", "cc", "memory");
}

static long iocs(int number)
{
    register long d0 asm("d0") = number;

    asm volatile("trap #15" : "+d"(d0) : : "d1", "d2", "a0", "a1", "a2", "cc", "memory");
    return d0;
}

static void tap(int code)
{
    key(code);
    key(code | 0x80);
}

static void empty(void)
{
    while (iocs(1)) {
        iocs(0);
    }
}

/* What comes before the return key: up to 12 characters. */
static void all(void)
{
    long c;
    int i;

    for (i = 0; i < 12; i++) {
        c = dos(0x08, 0, 0);
        note(c);
        if (c == 13) {
            return;
        }
    }
}

/* What is not asked: BREAK and COPY, and with CTRL C, P and N, which stop
   things or are about a printer; numbers that no key has, of which $6D opens
   the calculator of the ROM; OPT.1 with OPT.2, which does too. CTRL+S stops
   until the next key. What _FNCKEY defines is in ../screen/expand.c. */
static int left_out(int held, int lock, int code)
{
    if (code == 0x61 || code == 0x62 || (code >= 0x6D && code <= 0x71) || code > 0x73 || code == 0x3F) {
        return 1;
    }
    return (code >= 0x36 && code <= 0x3E) || code == 0x54 || code == 0x5E || (code >= 0x63 && code <= 0x6C)
        || (held == 0x71 && (code == 0x2C || code == 0x1A || code == 0x2F || code == 0x1F))
        || (held == 0x72 && code == 0x73) || code == lock;
}

/* Nothing held, no lock on, no key waiting. */
static void clean(void)
{
    register long d0 asm("d0") = 0x03;
    register long d1 asm("d1") = 0;

    asm volatile("trap #15" : "+d"(d0), "+d"(d1) : : "d2", "a0", "a1", "a2", "cc", "memory");
}

/* The shift keys, which are held, and locks, which are turned. */
static void sweep(int held, int lock)
{
    int code;

    note(0x53540000 | held << 8 | lock);
    for (code = 1; code < 0x78; code++) {
        if (left_out(held, lock, code)) {
            continue;
        }
        clean();
        if (lock) {
            tap(lock);
        }
        if (held) {
            key(held);
        }
        tap(code);
        if (held) {
            key(held | 0x80);
        }
        if (lock) {
            tap(lock);
        }
        tap(RETURN);
        note(0x10000 + code);
        all();
        empty();
    }
}

int main(void)
{
    long h;
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    /* A file for handle 0: its bytes but 0, and no key is forgotten. */
    note(0x53540001);
    CALL(0x39, LONG("\\KEYS"));
    CALL(0x3B, LONG("\\KEYS"));
    put("IN", "A\0\0B\x1a""C\xff\r\nDEFG", 13);
    h = CALL(0x3D, LONG("IN"), 0);
    CALL(0x46, h, 0);
    CALL(0x3E, h);
    tap(0x1E);
    tap(0x2E);
    for (i = 0; i < 4; i++) {
        note(dos(0x08, 0, 0));
    }
    for (i = 0; i < 4; i++) {
        note(CALL(0x0C, 8));
    }
    note(CALL(0x42, 0, LONG(0L), 1));
    CALL(0x3E, 0);
    tap(RETURN);
    all();
    CALL(0x41, LONG("IN"));
    CALL(0x3B, LONG("\\"));
    note(CALL(0x3A, LONG("KEYS")));

    sweep(0, 0);
    sweep(0x70, 0);
    sweep(0x71, 0);
    sweep(0x72, 0);
    sweep(0, 0x5A);
    sweep(0, 0x5D);

    /* When a shift key counts: held and its word taken by nobody, let go in
       the same way, let go before the key is read, held after it was typed. */
    note(0x53540003);
    CALL(0x21, 0x119, LONG("up"));
    CALL(0x21, 0x11F, LONG("hm"));
    CALL(0x21, 0x101, LONG("one"));
    CALL(0x21, 0x10B, LONG("eleven"));
    CALL(0x21, 0x117, LONG("in"));
    for (i = 0; i < 2 * 4 * 6; i++) {
        static const int probe[] = {0x3C, 0x36, 0x63, 0x5E};
        int held = i < 24 ? 0x70 : 0x71, code = probe[i / 6 % 4], way = i % 6;

        clean();
        note(0x10000 + i);
        if (way == 5) {
            tap(code);
        }
        key(held);
        if (way == 0) {
            empty();
        }
        if (way == 1) {
            tap(0x1E);
            note(dos(0x08, 0, 0));
            key(held | 0x80);
            empty();
        }
        if (way == 4) {
            key(held | 0x80);
        }
        if (way != 5) {
            tap(code);
        }
        if (way == 2) {
            key(held | 0x80);
        }
        tap(RETURN);
        all();
    }

    /* A shift key let go among the keys that _KFLUSH forgets. */
    clean();
    key(0x70);
    tap(0x1E);
    note(dos(0x08, 0, 0));
    key(0xF0);
    tap(0x1E);
    W32(0xFEC) = 2;
    note(CALL(0x0C, 8));
    tap(0x3C);
    tap(0x63);
    tap(RETURN);
    all();

    /* The second character of a key, when _KFLUSH comes between. The host
       sends Q when it sees the request. */
    note(0x53540002);
    tap(0x63);
    note(dos(0x08, 0, 0));
    tap(0x1E);
    tap(0x2E);
    W32(0xFEC) = 4;
    note(CALL(0x0C, 8));
    tap(RETURN);
    all();
    finish();
}
