/* Files through Human68k's DOS calls, in a folder of its own, \XNRT. The
   program moves to drive C when there is one; M0 has none, so it stays on A.
   The same file runs on M0 and on M3. Each result goes to a
   table: D0, and what a call wrote. $FE4 holds the address of the table, $FE8
   its length, and $FE0 gets `FILE` at the end.

   Searches are sorted by name here: the order of a directory belongs to the
   disk (FS-003). Dates and times are stored only where the program set them. */

#define W32(address) (*(volatile unsigned long *)(address))

static unsigned long table[4000];
static unsigned long *next = table;
static unsigned short code[2] = {0, 0x4ED2}; /* the call, then jmp (a2) */

/* A DOS call with `bytes` of arguments on the stack. */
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

/* Arguments as the stack has them. */
struct args {
    unsigned short word[8];
    int bytes;
};

static void w(struct args *a, unsigned short value)
{
    a->word[a->bytes / 2] = value;
    a->bytes += 2;
}

/* The arguments are words. LONG() is two of them. */
#define CALL(op, ...) call(op, (unsigned long[]){__VA_ARGS__}, sizeof((unsigned long[]){__VA_ARGS__}) / sizeof(unsigned long))
#define LONG(x) ((unsigned long)(x) >> 16), ((unsigned long)(x) & 0xFFFF)

static long call(int op, const unsigned long *values, int count)
{
    struct args a = {{0}, 0};
    int i;

    for (i = 0; i < count; i++) {
        w(&a, values[i]);
    }
    return dos(op, a.word, a.bytes);
}

static void note(long value)
{
    *next++ = value;
}

static unsigned char buffer[600];
static unsigned char files[60];

static void sum(const unsigned char *at, int bytes)
{
    unsigned long first = 0, second = 0;
    int i;

    for (i = 0; i < bytes; i++) {
        first += at[i];
        second += first;
    }
    note(first);
    note(second);
}

/* Every name a search finds, sorted, each with what FILES gives. */
static void search(const char *pattern, int attr)
{
    static unsigned char found[24][34];
    int count = 0, i, j;
    long d0 = CALL(0x4E, LONG(files), LONG(pattern), attr);

    note(d0);
    while (d0 >= 0 && count < 24) {
        for (i = 0; i < 34; i++) {
            found[count][i] = files[21 + i];
        }
        count++;
        d0 = CALL(0x4F, LONG(files));
    }
    note(d0);
    note(count);
    for (i = 0; i < count; i++) {
        for (j = i + 1; j < count; j++) {
            int k = 9;
            while (k < 32 && found[i][k] && found[i][k] == found[j][k]) {
                k++;
            }
            if (k < 32 && found[i][k] > found[j][k]) {
                unsigned char t[34];
                for (k = 0; k < 34; k++) {
                    t[k] = found[i][k];
                    found[i][k] = found[j][k];
                    found[j][k] = t[k];
                }
            }
        }
    }
    for (i = 0; i < count; i++) {
        const unsigned char *f = found[i];
        /* Only these two have a date the program set. */
        int dated = (f[9] == 'D' && f[13] == 'D') || (f[9] == 'M' && f[13] == 'D');

        note(f[0]);                               /* attribute */
        note(dated ? (f[1] << 24 | f[2] << 16 | f[3] << 8 | f[4]) : 0);
        note(f[5] << 24 | f[6] << 16 | f[7] << 8 | f[8]);
        /* The name. After its 0 the buffer keeps what was there. */
        for (j = 9; j < 32 && f[j]; j++) {
        }
        sum(f + 9, j - 9);
    }
}

static void fill(int seed, int bytes)
{
    int i;

    for (i = 0; i < bytes; i++) {
        buffer[i] = (unsigned char)(seed + i * 7);
    }
}

int main(void)
{
    long h, h2, h3;
    int i;
    static const char *const bad[] = {"A*.TXT", "A?.TXT", "LONGLONGNAME12345678.TXT", "A.TXTX", "", "\\", "CON",
                                      "A:\\XNRT\\..\\..\\X.TXT", "Z:\\X.TXT", "<>.TXT"};

    CALL(0x0E, 2);                                /* _CHGDRV to C, if it is there */
    note(dos(0x19, 0, 0) != 1);                   /* _CURDRV: not B */
    note(CALL(0x39, LONG("\\XNRT")));             /* _MKDIR */
    note(CALL(0x39, LONG("\\XNRT")));
    note(CALL(0x3B, LONG("\\XNRT")));             /* _CHDIR */
    note(CALL(0x47, 0, LONG(buffer)));            /* _CURDIR */
    sum(buffer, 70);
    note(CALL(0x3B, LONG("NOWHERE")));

    /* Write, seek, read. */
    h = CALL(0x3C, LONG("DATA.BIN"), 0x20);       /* _CREATE */
    note(h);
    fill(1, 300);
    note(CALL(0x40, h, LONG(buffer), LONG(300))); /* _WRITE */
    note(CALL(0x42, h, LONG(0), 1));              /* _SEEK */
    note(CALL(0x42, h, LONG(0), 2));
    note(CALL(0x42, h, LONG(-10), 2));
    note(CALL(0x42, h, LONG(5), 0));
    note(CALL(0x42, h, LONG(400), 0));
    note(CALL(0x42, h, LONG(-1), 0));
    note(CALL(0x3E, h));                          /* _CLOSE */
    note(CALL(0x3E, h));
    h = CALL(0x3D, LONG("DATA.BIN"), 0);          /* _OPEN to read */
    note(h);
    for (i = 0; i < 4; i++) {
        long got = CALL(0x3F, h, LONG(buffer), LONG(128)); /* _READ */
        note(got);
        sum(buffer, got > 0 ? got : 0);
    }
    note(CALL(0x40, h, LONG(buffer), LONG(4)));   /* writing a file open to read */
    h2 = CALL(0x45, h);                           /* _DUP */
    note(h2 >= 0);
    note(CALL(0x42, h, LONG(100), 0));
    note(CALL(0x42, h2, LONG(0), 1));             /* the offset is shared */
    h3 = 20;
    note(CALL(0x46, h, h3));                      /* _DUP2 */
    note(CALL(0x42, h3, LONG(0), 1));
    note(CALL(0x3E, h));
    note(CALL(0x3F, h2, LONG(buffer), LONG(10)));
    note(CALL(0x3E, h2));
    note(CALL(0x3E, h3));

    /* Change the middle of a file. */
    h = CALL(0x3D, LONG("DATA.BIN"), 2);
    note(h);
    note(CALL(0x42, h, LONG(50), 0));
    fill(99, 20);
    note(CALL(0x40, h, LONG(buffer), LONG(20)));
    note(CALL(0x42, h, LONG(40), 0));
    note(CALL(0x3F, h, LONG(buffer), LONG(40)));
    sum(buffer, 40);
    note(CALL(0x42, h, LONG(0), 2));
    note(CALL(0x40, h, LONG(buffer), LONG(0)));   /* nothing written */
    note(CALL(0x3E, h));

    /* Missing, existing, and names that are no names. */
    note(CALL(0x3D, LONG("NONE.TXT"), 0));
    note(CALL(0x3D, LONG("NOWHERE\\X.TXT"), 0));
    note(CALL(0x5B, LONG("DATA.BIN"), 0x20));     /* _NEWFILE */
    for (i = 0; i < (int)(sizeof(bad) / sizeof(*bad)); i++) {
        long got = CALL(0x3C, LONG(bad[i]), 0x20);
        note(got);
        if (got >= 0) {
            CALL(0x3E, got);
        }
    }

    /* Names, paths and a folder inside. */
    h = CALL(0x3C, LONG("lower.txt"), 0x20);
    note(h);
    note(CALL(0x40, h, LONG("abc"), LONG(3)));
    note(CALL(0x3E, h));
    h = CALL(0x3C, LONG("\x8a\xbf\x8e\x9a.TXT"), 0x20); /* kanji */
    note(h);
    note(CALL(0x3E, h));
    note(CALL(0x39, LONG("SUB")));
    h = CALL(0x3C, LONG("\\XNRT\\SUB\\B.DAT"), 0x20);
    note(h);
    note(CALL(0x3E, h));
    h = CALL(0x3C, LONG("/XNRT/SUB/C.DAT"), 0x20);
    note(h);
    note(CALL(0x3E, h));
    note(CALL(0x3B, LONG("SUB")));
    note(CALL(0x47, 0, LONG(buffer)));
    sum(buffer, 70);
    note(CALL(0x3D, LONG("..\\DATA.BIN"), 0) >= 0); /* left open: DATA.BIN is deleted while open below */
    note(CALL(0x3B, LONG("..")));
    note(CALL(0x47, dos(0x19, 0, 0) + 1, LONG(buffer))); /* the drive by number */
    sum(buffer, 70);
    note(CALL(0x3A, LONG("SUB")));                /* _RMDIR, not empty */

    /* A file deleted while it is open: the name is gone at once and the
       handle still reads. It is never closed: closing it stops Human68k 3.02. */
    h = CALL(0x3C, LONG("OPEN.DEL"), 0x20);
    note(CALL(0x40, h, LONG("opened"), LONG(6)));
    note(CALL(0x42, h, LONG(0), 0));
    note(CALL(0x41, LONG("OPEN.DEL")));           /* _DELETE while open */
    note(CALL(0x3D, LONG("OPEN.DEL"), 0));
    note(CALL(0x41, LONG("OPEN.DEL")));
    buffer[0] = 0;
    note(CALL(0x3F, h, LONG(buffer), LONG(6)));
    sum(buffer, 6);
    note(CALL(0x4E, LONG(files), LONG("OPEN.*"), 0x20));

    /* Attributes and dates. */
    note(CALL(0x43, LONG("DATA.BIN"), 0xFFFF));   /* _CHMOD, ask */
    note(CALL(0x43, LONG("DATA.BIN"), 0x21));     /* read-only */
    note(CALL(0x43, LONG("DATA.BIN"), 0xFFFF));
    note(CALL(0x3D, LONG("DATA.BIN"), 1));
    note(CALL(0x41, LONG("DATA.BIN")));           /* _DELETE */
    note(CALL(0x43, LONG("DATA.BIN"), 0x20));
    note(CALL(0x43, LONG("SUB"), 0xFFFF));
    note(CALL(0x43, LONG("NONE.TXT"), 0xFFFF));
    h = CALL(0x3C, LONG("DATED.TXT"), 0x20);
    note(CALL(0x57, h, LONG(0)) > 0);             /* _FILEDATE, ask: the time it was made */
    note(CALL(0x57, h, LONG(0x5A3C4A5B)) & 0xFFFF0000UL);
    note(CALL(0x57, h, LONG(0)));
    note(CALL(0x3E, h));

    /* Searches. */
    search("*.*", 0x3F);
    search("*.TXT", 0x20);
    search("?????.*", 0x3F);
    search("SUB\\*.*", 0x3F);
    search("SUB", 0x10);
    search("NONE*.*", 0x3F);

    /* Rename, delete, and the folder goes. */
    note(CALL(0x56, LONG("DATED.TXT"), LONG("MOVED.TXT"))); /* _RENAME */
    note(CALL(0x56, LONG("MOVED.TXT"), LONG("SUB\\MOVED.TXT")));
    note(CALL(0x56, LONG("NONE.TXT"), LONG("X.TXT")));
    note(CALL(0x56, LONG("lower.txt"), LONG("DATA.BIN")));
    search("SUB\\*.*", 0x3F);
    note(CALL(0x41, LONG("SUB\\B.DAT")));
    note(CALL(0x41, LONG("SUB\\C.DAT")));
    note(CALL(0x41, LONG("SUB\\MOVED.TXT")));
    note(CALL(0x41, LONG("SUB\\MOVED.TXT")));
    note(CALL(0x3A, LONG("SUB")));
    note(CALL(0x41, LONG("DATA.BIN")));
    note(CALL(0x41, LONG("lower.txt")));
    note(CALL(0x41, LONG("\x8a\xbf\x8e\x9a.TXT")));
    search("*.*", 0x3F);
    note(CALL(0x3B, LONG("\\")));
    note(CALL(0x3A, LONG("XNRT")));

    /* The longest path: three folders of 18 bytes make 56 as _CURDIR writes
       it. A fourth folder of 1 to 3 bytes makes 58 to 60; one of 4 bytes is
       refused. */
    {
        static const char *const deep[] = {"\\ABCDEFGHIJKLMNOPQR", "\\ABCDEFGHIJKLMNOPQR\\ABCDEFGHIJKLMNOPQR",
                                           "\\ABCDEFGHIJKLMNOPQR\\ABCDEFGHIJKLMNOPQR\\ABCDEFGHIJKLMNOPQR"};
        static char path[100];
        int n;

        for (i = 0; i < 3; i++) {
            note(CALL(0x39, LONG(deep[i])));
        }
        for (n = 1; n <= 4; n++) {
            int k = 0, j;
            for (j = 0; deep[2][j]; j++) {
                path[k++] = deep[2][j];
            }
            path[k++] = '\\';
            for (j = 0; j < n; j++) {
                path[k++] = '1' + j;
            }
            path[k] = 0;
            note(CALL(0x39, LONG(path)));          /* _MKDIR */
            note(CALL(0x3B, LONG(path)));          /* _CHDIR */
            buffer[0] = 0;
            note(CALL(0x47, 0, LONG(buffer)));
            for (j = 0; buffer[j]; j++) {
            }
            note(j);
            CALL(0x3B, LONG("\\"));
            note(CALL(0x3A, LONG(path)));          /* _RMDIR */
        }
        for (i = 2; i >= 0; i--) {
            note(CALL(0x3A, LONG(deep[i])));
        }
    }

    /* The standard handles. */
    note(CALL(0x40, 1, LONG("xnr\r\n"), LONG(5)));
    for (i = 0; i < 5; i++) {
        note(CALL(0x44, 0, i));                   /* _IOCTRL mode 0: device information */
    }
    note(CALL(0x3E, 40));

    W32(0xfe4) = (unsigned long)table;
    W32(0xfe8) = (unsigned long)next - (unsigned long)table;
    W32(0xfe0) = 0x46494c45;
    for (;;) {
    }
}
