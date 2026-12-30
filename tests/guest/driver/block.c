/* A disk whose driver CONFIG.SYS loads (DOS-007, W6.3): drive C. */
#define MARKER (0x424C4B30 + PART) /* BLK1 */
#define TABLE 6000
#include "../exec/common.h"
#include "driver.h"

#define put(number, call) \
    do { \
        long d0 = (call); \
        note(0x53540000 | (number)); \
        note(d0); \
    } while (0)

static void longs(const void *at, int count)
{
    const long *from = at;

    while (count--) {
        note(*from++);
    }
}

/* The commands asked so far, as bits: how many times depends on the buffers. */
static void commands(void)
{
    long s = super(), i, set = 0;
    long count = *(long *)(header + 26);

    for (i = 1; i < count && i < 400; i++) {
        set |= 1L << (*(unsigned char **)(header + 22))[i * 64 + 2];
    }
    note(set & 0x130);
    CALL(0x20, LONG(s));
}

/* The disk as the driver has it. */
static void disk(void)
{
    long s = super(), i, k, sum;
    unsigned char *at = *(unsigned char **)(header + 264);

    for (k = 0; k < 64; k++) {
        for (sum = i = 0; i < 1024; i++) {
            /* a folder below the root holds the time it was made */
            int time = at[k * 1024] == '.' && i % 32 >= 22 && i % 32 < 26;

            sum = sum * 31 + (time ? 0 : at[k * 1024 + i]);
        }
        if (k != 1) { /* the root holds times */
            note(sum);
        }
    }
    for (i = 0; i < 6; i++) {
        longs(at + 1024 + i * 32, 5);
        longs(at + 1024 + i * 32 + 26, 1);
    }
    longs(at, 8);
    CALL(0x20, LONG(s));
}

#if PART == 3
/* The long form of the calls about sectors, and names that DOS makes. */
static int forms(void)
{
    static const char *const names[] = {"C:\\T?8.TMP", "C:\\V?9"};
    long i, k, n, h;

    find("\001XNRDISK");
    put(1, CALL(0x3C, LONG("C:\\ONE"), 0x20));
    put(2, CALL(0x40, 5, LONG("sector"), LONG(6)));
    put(3, CALL(0x3E, 5));
    CALL(0x1F, 0);
    for (i = 0; i < 2048; i++) buffer[i] = 0;
    put(4, CALL(0xF3, LONG(buffer), 3, 2, 1));
    longs(buffer, 2);
    for (i = 0; i < 2048; i++) buffer[i] = 0;
    put(5, CALL(0xF3, LONG((unsigned long)buffer | 0x80000000), 3, LONG(1), LONG(2)));
    longs(buffer + 1024, 2);
    buffer[0] = 'L';
    put(6, CALL(0xF4, LONG((unsigned long)buffer | 0x80000000), 3, LONG(9), LONG(1)));
    for (i = 0; i < 2048; i++) buffer[i] = 0;
    put(7, CALL(0xF3, LONG(buffer), 3, 9, 1));
    longs(buffer, 2);
    for (k = 0; k < sizeof names / sizeof *names; k++) {
        static char name[24];

        for (n = 0; n < 3; n++) {
            for (i = 0; i < 24; i++) name[i] = 0;
            for (i = 0; names[k][i]; i++) name[i] = names[k][i];
            if (k == 0 && n == 2) {
                /* on the drive that is the current one */
                CALL(0x0E, 2);
                for (i = 0; i < 24; i++) name[i] = i < 7 ? "U??.TMP"[i] : 0;
            }
            put(k * 16 + n, h = CALL(0x5A, LONG(name), 0x20));
            longs(name, 5);
            if (h > 0) {
                CALL(0x3E, h);
            }
        }
        CALL(0x0E, 0);
    }
    finish();
    return 0;
}
#endif

#if PART == 2
/* What the driver itself is asked, where the buffers of DOS have no part. */
static int requests(void)
{
    static const unsigned char how[] = {0, 2, 3, 4, 5, 9};
    long s, i;
    unsigned char *log;

    find("\001XNRDISK");
    log = *(unsigned char **)(header + 22);
    note(CALL(0x36, 3, LONG(buffer)));
    for (i = 0; i < sizeof how; i++) {
        seen_requests = 0;
        s = super();
        *(long *)(header + 26) = 0;
        CALL(0x20, LONG(s));
        put(i, CALL(0x0F, how[i] << 8 | 3));
        s = super();
        note(*(long *)(header + 26));
        longs(log, 2);
        note(*(long *)(log + 12));
        note(*(long *)(log + 44));
        *(long *)(header + 26) = 0;
        CALL(0x20, LONG(s));
    }
    put(20, CALL(0x3C, LONG("C:\\ONE"), 0x20));
    put(21, CALL(0x40, 5, LONG(buffer), LONG(1500)));
    put(22, CALL(0x3E, 5));
    s = super();
    note(*(long *)(header + 26));
    for (i = 0; i < *(long *)(header + 26) && i < 40; i++) {
        note(log[i * 64 + 2] << 24 | log[i * 64 + 1] << 16 | log[i * 64 + 46]);
        if (log[i * 64 + 2] > 3) {
            longs(log + i * 64 + 18, 2);
        }
    }
    CALL(0x20, LONG(s));
    finish();
    return 0;
}
#endif

int main(void)
{
    static unsigned char dpb[96];
    long h, i, s;

#if PART == 2
    return requests();
#elif PART == 3
    return forms();
#endif

    find("\001XNRDISK");
    show_init();
    put(1, CALL(0x0E, 0));
    put(2, CALL(0x36, 3, LONG(buffer)));
    longs(buffer, 2);
    for (i = 0; i < 24; i++) ((long *)dpb)[i] = 0;
    put(3, CALL(0x32, 3, LONG(dpb)));
    longs(dpb, 4);
    note(*(short *)(dpb + 16));
    note(*(long *)(dpb + 18) == (long)header);
    note(dpb[22]);
    put(4, CALL(0x0F, 3));
    put(5, CALL(0x44, 4, 3, LONG(buffer), LONG(4)));
    put(6, CALL(0x44, 8, 3));
    put(7, CALL(0x3C, LONG("C:\\ONE.TXT"), 0x20));
    h = CALL(0x3D, LONG("C:\\ONE.TXT"), 2);
    note(h);
    for (i = 0; i < 2048; i++) buffer[i] = i * 7 + (i >> 8);
    put(8, CALL(0x40, h, LONG(buffer), LONG(2000)));
    put(9, CALL(0x42, h, LONG(1000), 0));
    put(10, CALL(0x3F, h, LONG(buffer), LONG(2000)));
    longs(buffer, 3);
    put(11, CALL(0x57, h, LONG(0x5A9A6000)));
    CALL(0x1F, 0);
    put(12, CALL(0x39, LONG("C:\\SUB")));
    put(13, CALL(0x3B, LONG("C:\\SUB")));
    put(14, h = CALL(0x3C, LONG("C:TWO.LON"), 0x20));
    put(15, CALL(0x40, h, LONG(buffer), LONG(10)));
    put(16, CALL(0x3E, h));
    put(17, CALL(0x4E, LONG(buffer), LONG("C:*.*"), 0x3F));
    longs(buffer + 30, 5);
    put(18, CALL(0x4F, LONG(buffer)));
    put(19, CALL(0x4F, LONG(buffer)));
    longs(buffer + 26, 6);
    put(20, CALL(0x56, LONG("C:TWO.LON"), LONG("C:\\THREE")));
    put(21, CALL(0x36, 3, LONG(buffer)));
    longs(buffer, 2);
    put(22, CALL(0x3A, LONG("C:\\SUB")));
    put(23, CALL(0x3B, LONG("C:\\")));
    put(24, CALL(0x3A, LONG("C:\\SUB")));
    put(25, CALL(0x41, LONG("C:\\ONE.TXT")));
    commands();
    disk();
    /* its sectors */
    s = super();
    put(30, CALL(0xF3, LONG(buffer), 3, 0, 1));
    longs(buffer, 4);
    buffer[0] = 'X';
    put(31, CALL(0xF4, LONG(buffer), 3, 60, 2));
    put(32, CALL(0xF3, LONG(buffer), 3, 64, 1));
    put(33, CALL(0xF3, LONG(buffer), 3, 63, 2));
    CALL(0x20, LONG(s));
    /* a full disk */
    put(34, h = CALL(0x3C, LONG("C:\\FULL"), 0x20));
    for (i = 0; i < 2048; i++) buffer[i] = i;
    for (i = 0; i < 33; i++) put(35, CALL(0x40, h, LONG(buffer), LONG(2048)));
    put(36, CALL(0x3E, h));
    put(37, CALL(0x36, 3, LONG(buffer)));
    longs(buffer, 2);
    put(38, CALL(0x4E, LONG(buffer), LONG("C:\\FULL"), 0x3F));
    longs(buffer + 26, 2);
    put(39, CALL(0x3C, LONG("C:\\MORE"), 0x20));
    CALL(0x1F, 0);
    put(40, CALL(0x0E, 2));
    put(41, CALL(0x19));
    put(42, CALL(0x0E, 0));
    disk();
    put(43, CALL(0x3D, LONG("D:\\X"), 0));
    finish();
}
