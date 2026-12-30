/* The sprite calls of IOCS, $C0 to $CF. The same file runs on M0 and M3. $FE4
   holds the address of the table, $FE8 its length, and $FE0 gets `SPRT`. */
#define MARKER 0x53505254
#define TABLE 6000
#include "../exec/common.h"

static long r[5];

static long iocs(int number, long d1, long d2, long d3, long d4, long d5, void *a1)
{
    register long r0 __asm__("d0") = number;
    register long r1 __asm__("d1") = d1;
    register long r2 __asm__("d2") = d2;
    register long r3 __asm__("d3") = d3;
    register long r4 __asm__("d4") = d4;
    register long r5 __asm__("d5") = d5;
    register void *p __asm__("a1") = a1;

    __asm__ volatile("trap #15" : "+d"(r0), "+d"(r1), "+d"(r2), "+d"(r3), "+d"(r4), "+d"(r5), "+a"(p) : : "a0", "cc", "memory");
    r[0] = r1;
    r[1] = r2;
    r[2] = r3;
    r[3] = r4;
    r[4] = r5;
    note(r0);
    note((char *)p - (char *)a1);
    return r0;
}

static void kept(void)
{
    int i;

    for (i = 0; i < 5; i++) {
        note(r[i]);
    }
}

static void look(void)
{
    unsigned short *at;
    unsigned long sum;
    int part, i, ssp = dos(0x20, "\0\0\0\0", 4);
    static const unsigned long parts[][2] = {{0xEB0000, 0x400}, {0xEB8000, 0x4000}, {0xEBC000, 0x2000}, {0xEBE000, 0x2000}, {0xE82200, 0x200}};

    for (part = 0; part < 5; part++) {
        sum = 0;
        at = (unsigned short *)parts[part][0];
        for (i = 0; i < (int)parts[part][1]; i += 2) {
            sum = (sum << 1 | sum >> 31) + *at++;
        }
        note(sum);
    }
    for (i = 0; i < 9; i++) {
        note(((unsigned short *)0xEB0800)[i]);
    }
    note(*(unsigned short *)0xE82600);
    dos(0x20, &ssp, 4);
}

static unsigned char shape[256], got[256];

static void step(int number)
{
    note(0x53540000 + number);
}

int main(void)
{
    static const long numbers[] = {0, 1, 5, 127, 128, 255, 256, 0x80000000, 0x80000003, 0x8000007F, 0x80000080};
    static const char modes[] = {0, 2, 3, 6, 8, 10, 12, 14, 4, 16};
    int i, j;

    for (i = 0; i < 256; i++) {
        shape[i] = i * 7 + (i >> 3);
    }
    step(1);
    for (i = 0; i < 10; i++) {
        iocs(0x10, modes[i], 0, 0, 0, 0, 0);
        note(modes[i]);
        note(iocs(0xC1, 0, 0, 0, 0, 0, 0));
        look();
        iocs(0xC0, 0, 0, 0, 0, 0, 0);
        look();
        iocs(0xC1, 0, 0, 0, 0, 0, 0);
        look();
        iocs(0xC2, 0, 0, 0, 0, 0, 0);
        look();
        iocs(0xC6, 0x80000001, 20, 30, 0x111, 3, 0);
        iocs(0xC8, 0x80000000, 4, 5, 0, 0, 0);
        iocs(0xCA, 0, 1, 1, 0, 0, 0);
        iocs(0xCF, 3, 1, 0x1234, 0, 0, 0);
        look();
    }
    iocs(0x10, 6, 0, 0, 0, 0, 0);
    iocs(0xC0, 0, 0, 0, 0, 0, 0);
    iocs(0xC1, 0, 0, 0, 0, 0, 0);

    step(2);
    for (i = 0; i < 11; i++) {
        for (j = 0; j < 3; j++) {
            note(0x10000 + i);
            iocs(0xC4, numbers[i], j, 0, 0, 0, shape);
            look();
            for (int k = 0; k < 256; k++) {
                got[k] = 0xAA;
            }
            iocs(0xC5, numbers[i], j, 0, 0, 0, got);
            note(*(long *)got);
            note(*(long *)(got + 28));
            note(*(long *)(got + 124));
            note(*(long *)(got + 252));
        }
        iocs(0xC3, numbers[i], 0, 0, 0, 0, 0);
        look();
    }

    step(3);
    for (i = 0; i < 11; i++) {
        note(0x10000 + i);
        iocs(0xC6, numbers[i], 100 + i, 200 + i, 0x1234 + i, i & 3, 0);
        kept();
        iocs(0xC7, numbers[i], 0x55, 0x66, 0x77, 0x88, 0);
        kept();
        iocs(0xC6, numbers[i], -1, 7, -1, -1, 0);
        iocs(0xC7, numbers[i], 0, 0, 0, 0, 0);
        kept();
        iocs(0xC6, numbers[i], 0x12345, 0x23456, 0x34567, 0x45678, 0);
        look();
        iocs(0xC7, numbers[i], 0, 0, 0, 0, 0);
        kept();
    }

    step(4);
    for (i = 0; i < 11; i++) {
        note(0x10000 + i);
        iocs(0xC8, numbers[i], 50 + i, 60 + i, 0, 0, 0);
        kept();
        iocs(0xC9, numbers[i], 1, 2, 3, 4, 0);
        kept();
        iocs(0xC8, numbers[i], -1, 0x12345, 0, 0, 0);
        iocs(0xC9, numbers[i], 1, 2, 3, 4, 0);
        kept();
        iocs(0xCA, numbers[i], i & 1, i >> 1 & 1, 0, 0, 0);
        kept();
        look();
        iocs(0xCB, numbers[i], 9, 9, 9, 9, 0);
        kept();
        iocs(0xCA, numbers[i], -1, 1, 0, 0, 0);
        iocs(0xCA, numbers[i], 1, -1, 0, 0, 0);
        iocs(0xCA, numbers[i], 5, 7, 0, 0, 0);
        iocs(0xCB, numbers[i], 9, 9, 9, 9, 0);
        look();
    }

    step(5);
    for (i = 0; i < 11; i++) {
        note(0x10000 + i);
        iocs(0xCC, numbers[i], 0x4321 + i, 0, 0, 0, 0);
        kept();
        look();
        iocs(0xCD, numbers[i], i, i * 7, 0x1111 * i, 0, 0);
        iocs(0xCD, numbers[i], 63, 63, 0x5555, 0, 0);
        iocs(0xCD, numbers[i], 64, 3, 0x6666, 0, 0);
        iocs(0xCD, numbers[i], 3, 64, 0x7777, 0, 0);
        iocs(0xCD, numbers[i], -1, 3, 0x7878, 0, 0);
        kept();
        look();
        iocs(0xCE, numbers[i], i, i * 7, 0, 0, 0);
        kept();
        iocs(0xCE, numbers[i], 64, 3, 0, 0, 0);
        iocs(0xCE, numbers[i], 3, 64, 0, 0, 0);
    }

    step(6);
    for (i = 0; i < 11; i++) {
        note(0x10000 + i);
        for (j = -1; j < 18; j++) {
            iocs(0xCF, numbers[i], j, 0x2222 + i * 16 + j, 0, 0, 0);
            iocs(0xCF, numbers[i], j, -1, 0, 0, 0);
        }
        kept();
        look();
    }
    iocs(0xCF, 16, 2, 0x1111, 0, 0, 0);
    iocs(0xCF, 0x13, 2, 0x1111, 0, 0, 0);
    iocs(0xCF, 3, 0, 0x3333, 0, 0, 0);
    iocs(0xCF, 3, 0, 0x13333, 0, 0, 0);
    iocs(0xCF, 0x10003, 0x10004, 0x3334, 0, 0, 0);
    look();

    /* What $C0 leaves, and every call where there are no sprites. */
    step(7);
    iocs(0xC4, 3, 1, 0, 0, 0, shape);
    iocs(0xCC, 0, 0x1234, 0, 0, 0, 0);
    iocs(0xCC, 1, 0x2345, 0, 0, 0, 0);
    iocs(0xC0, 0, 0, 0, 0, 0, 0);
    look();
    iocs(0x10, 16, 0, 0, 0, 0, 0);
    for (i = 0xC0; i < 0xD0; i++) {
        note(0x10000 + i);
        iocs(i, 0x80000001, 2, 3, 4, 1, got);
        kept();
        look();
    }
    note(*(long *)got);
    iocs(0x10, 16, 0, 0, 0, 0, 0);
    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = (unsigned long)next - (unsigned long)table;
    W32(0xFE0) = MARKER;
    for (;;) {
    }
}
