/* A byte written to the words of the video devices: by the CPU, by its
 * read-modify-write instructions, and by DMA in bytes, words and longs. */
#define MARKER 0x48414C46 /* HALF */
#define TABLE 4000
#include "../exec/common.h"

#define B(a) (*(volatile unsigned char *)(a))
#define W(a) (*(volatile unsigned short *)(a))
#define L(a) (*(volatile unsigned long *)(a))
#define DMA 0xE84080UL

static unsigned long source[8];

static void dma(unsigned long to, int port, int size, int step, int count)
{
    B(DMA) = 0xFF;
    B(DMA + 4) = port;
    B(DMA + 5) = size << 4 | 1;
    B(DMA + 6) = step;
    W(DMA + 0xA) = count;
    L(DMA + 0xC) = (unsigned long)source;
    L(DMA + 0x14) = to;
    B(DMA + 0x29) = 5;
    B(DMA + 0x31) = 5;
    B(DMA + 7) = 0x80;
    while (!(B(DMA) & 0x90)) ;
    note((unsigned long)B(DMA) << 8 | B(DMA + 1));
    B(DMA) = 0xFF;
}

int main(void)
{
    static const unsigned long places[] = {0xEB0010, 0xEB0800, 0xEB8010, 0xEBC010, 0xE82010, 0xE82210, 0xE00010, 0xC00010};
    int i, k, j;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    dos(0x20, (unsigned long[]){0}, 4);
    for (i = 0; i < 8; i++) source[i] = 0x01120304UL + i * 0x10101010UL;
    for (i = 0; i < 8; i++) for (k = 0; k < 14; k++) {
        unsigned long at = places[i];
        note(0x53540000 + (i << 8) + k);
        for (j = 0; j < 4; j++) W(at + j * 2) = 0;
        switch (k) {
        case 0: B(at) = 0x51; break;
        case 1: B(at + 1) = 0x51; break;
        case 2: B(at) = 0x51; B(at + 1) = 0x23; break;
        case 3: __asm__ volatile("movep.l %0,0(%1)" : : "d"(0x51231507), "a"(at)); break;
        case 4: __asm__ volatile("bset #1,(%0)" : : "a"(at + 1) : "cc"); break;
        case 5: __asm__ volatile("st (%0)" : : "a"(at)); break;
        case 6: __asm__ volatile("addq.b #3,(%0)" : : "a"(at + 1) : "cc"); break;
        case 7: L(at) = 0x51231507; break;
        case 8: dma(at, 0x08, 0, 5, 4); break;
        case 9: dma(at, 0x08, 1, 5, 2); break;
        case 10: dma(at, 0x08, 2, 5, 1); break;
        case 11: dma(at + 1, 0x08, 0, 5, 1); break;
        case 12: dma(at, 0x08, 3, 5, 3); break;
        case 13: dma(at, 0x00, 0, 5, 3); break;
        }
        note(L(at));
        note(L(at + 4));
    }
    finish();
    return 0;
}
