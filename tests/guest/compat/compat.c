/* Compatibility test for IOCS $8E (_BOOTINF), $A0 (_SFTJIS), $A1 (_JISSFT),
   $A2 (_AKCONV), $A3 (_RMACNV), $A4 (_DAKJOB), $A5 (_HANJOB), and FE $FEFE (_FEVARG).
   Runs identically on M0 (IPLROM 1.1 + Human68k 3.02 + FLOAT2.X) and M3. */
#define MARKER 0x434F4D50 /* COMP */
#define TABLE 2000
#include "../exec/common.h"

static unsigned long iocs1(unsigned long fn, unsigned long d1)
{
    register unsigned long r0 __asm__("d0") = fn;
    register unsigned long r1 __asm__("d1") = d1;
    __asm__ volatile("trap #15"
                     : "+d"(r0), "+d"(r1)
                     :
                     : "d2", "a0", "a1", "cc", "memory");
    return r0;
}

static unsigned long iocs_a1(unsigned long fn, void *ptr)
{
    register unsigned long r0 __asm__("d0") = fn;
    register void *a1 __asm__("a1") = ptr;
    __asm__ volatile("trap #15"
                     : "+d"(r0), "+a"(a1)
                     :
                     : "d1", "d2", "a0", "cc", "memory");
    return r0;
}

int main(void)
{
    int i, mode;

    /* $8E _BOOTINF */
    note(iocs1(0x8E, 0));

    /* $A0 _SFTJIS */
    {
        static const unsigned short samples[] = {
            0x8140, 0x817E, 0x8180, 0x819E, 0x819F, 0x81FC,
            0x824F, 0x8260, 0x829F, 0x889F, 0x9FFC, 0xE040,
            0xE09E, 0xE09F, 0xE0FC, 0xEA9F, 0xEAA4, 0xEFFC,
            0x0041, 0x8040, 0xA040, 0x817F, 0x813F, 0x81FD
        };
        for (i = 0; i < (int)(sizeof(samples) / sizeof(samples[0])); i++) {
            note(iocs1(0xA0, samples[i]));
        }
    }

    /* $A1 _JISSFT */
    {
        static const unsigned short samples[] = {
            0x2121, 0x215F, 0x2160, 0x217E, 0x2221, 0x227E,
            0x2330, 0x2421, 0x3021, 0x5E7E, 0x5F21, 0x7426,
            0x7E7E, 0x2021, 0x7F21, 0x2120, 0x217F
        };
        for (i = 0; i < (int)(sizeof(samples) / sizeof(samples[0])); i++) {
            note(iocs1(0xA1, samples[i]));
        }
    }

    /* $A2 _AKCONV: all 256 byte values in modes 0..3 */
    for (mode = 0; mode < 4; mode++) {
        for (i = 0; i < 256; i++) {
            note(iocs1(0xA2, ((unsigned long)mode << 16) | (unsigned long)i));
        }
    }

    /* $A4 _DAKJOB */
    {
        static const unsigned short dak[] = {
            0x82A4,
            0x82A9, 0x82AB, 0x82AD, 0x82AF, 0x82B1,
            0x82B3, 0x82B5, 0x82B7, 0x82B9, 0x82BB,
            0x82BD, 0x82BF, 0x82C2, 0x82C4, 0x82C6,
            0x82CD, 0x82D0, 0x82D3, 0x82D6, 0x82D9,
            0x8345,
            0x834A, 0x834C, 0x834E, 0x8350, 0x8352,
            0x8354, 0x8356, 0x8358, 0x835A, 0x835C,
            0x835E, 0x8360, 0x8363, 0x8365, 0x8367,
            0x836E, 0x8371, 0x8374, 0x8377, 0x837A,
            0x82A0, 0x82AA, 0x8140, 0x0041
        };
        for (i = 0; i < (int)(sizeof(dak) / sizeof(dak[0])); i++) {
            unsigned char buf[4];
            buf[0] = (unsigned char)(dak[i] >> 8);
            buf[1] = (unsigned char)(dak[i] & 0xFF);
            buf[2] = 0x55;
            buf[3] = 0xAA;
            note(iocs_a1(0xA4, buf + 2));
            note(((unsigned long)buf[0] << 24) | ((unsigned long)buf[1] << 16) | ((unsigned long)buf[2] << 8) | buf[3]);
        }
    }

    /* $A5 _HANJOB */
    {
        static const unsigned short han[] = {
            0x82CD, 0x82D0, 0x82D3, 0x82D6, 0x82D9,
            0x836E, 0x8371, 0x8374, 0x8377, 0x837A,
            0x82CE, 0x836F, 0x82A9, 0x8140
        };
        for (i = 0; i < (int)(sizeof(han) / sizeof(han[0])); i++) {
            unsigned char buf[4];
            buf[0] = (unsigned char)(han[i] >> 8);
            buf[1] = (unsigned char)(han[i] & 0xFF);
            buf[2] = 0x55;
            buf[3] = 0xAA;
            note(iocs_a1(0xA5, buf + 2));
            note(((unsigned long)buf[0] << 24) | ((unsigned long)buf[1] << 16) | ((unsigned long)buf[2] << 8) | buf[3]);
        }
    }

    /* $A3 _RMACNV */
    {
        static const char *const seqs[] = {
            "A", "a", "ka", "ga", "pa", "sha", "kya", "kka",
            "NA", "NN", "NK", "NYA", "TSU", "tsu", "ZYA", "KS", "-.,[]/@`"
        };
        int s, j;
        for (s = 0; s < (int)(sizeof(seqs) / sizeof(seqs[0])); s++) {
            unsigned char work[8] = {0, 0, 0, 0, 0, 0, 0, 0};
            for (j = 0; seqs[s][j]; j++) {
                unsigned char out[8] = {0, 0, 0, 0, 0, 0, 0, 0};
                register unsigned long r0 __asm__("d0") = 0xA3;
                register unsigned long r1 __asm__("d1") = (unsigned char)seqs[s][j];
                register void *ra1 __asm__("a1") = work;
                register void *ra2 __asm__("a2") = out;
                __asm__ volatile("trap #15"
                                 : "+d"(r0), "+d"(r1), "+a"(ra1), "+a"(ra2)
                                 :
                                 : "d2", "a0", "cc", "memory");
                note(r0);
                note(((unsigned long)out[0] << 24) | ((unsigned long)out[1] << 16) |
                     ((unsigned long)out[2] << 8) | out[3]);
            }
        }
    }

    /* $FEFE _FEVARG */
    {
        unsigned long out0, out1;
        __asm__ volatile(
            "moveq #0,%%d0\n\t"
            "moveq #0,%%d1\n\t"
            ".short 0xFEFE\n\t"
            "move.l %%d0,%0\n\t"
            "move.l %%d1,%1"
            : "=d"(out0), "=d"(out1)
            :
            : "d0", "d1", "cc");
        note(out0);
        note(out1);
    }

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = (unsigned long)((char *)next - (char *)table);
    W32(0xFE0) = MARKER;
    for (;;) {}
}
