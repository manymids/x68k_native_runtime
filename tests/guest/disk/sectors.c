/* The sectors of drive B by IOCS, together with its files. */
#define MARKER 0x53454354 /* SECT */
#define TABLE 4000
#include "../exec/common.h"
#include "disk.h"

static long data_after, address_after;

static long iocs(long number, long d1, long d2, long d3, void *a1)
{
    register long r0 __asm__("d0") = number;
    register long r1 __asm__("d1") = d1;
    register long r2 __asm__("d2") = d2;
    register long r3 __asm__("d3") = d3;
    register void *p __asm__("a1") = a1;
    __asm__ volatile("trap #15" : "+d"(r0), "+d"(r1), "+d"(r2), "+d"(r3), "+a"(p) : : "a0", "cc", "memory");
    data_after = r2;
    address_after = (long)p - (long)a1;
    return r0;
}

#define UNIT 0x9170L
#define PLACE(cylinder, head, record) (0x03000000L | (long)(cylinder) << 16 | (head) << 8 | (record))

static void moved(long number, long place, long length)
{
    note(iocs(number, UNIT, place, length, bytes));
    note(data_after);
    note(address_after);
}

int main(void)
{
    long file;
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    raw(0, sector);

    step(1); /* Reading. Sector 5 below the files is cylinder 0, head 0, record 6. */
    file = make("B:\\ONE.TXT", 0x20);
    for (i = 0; i < 2000; i++) bytes[i] = i;
    note(store(file, 2000)); note(shut(file));
    for (i = 0; i < 4096; i++) bytes[i] = 0xCC;
    moved(0x46, PLACE(0, 0, 6), 1024);
    note(*(long *)bytes); note(*(long *)(bytes + 1024));
    moved(0x46, PLACE(0, 1, 4), 2048); note(sum(bytes, 2048));
    moved(0x46, PLACE(0, 0, 7), 4096); note(sum(bytes, 4096));
    moved(0x46, PLACE(0, 1, 7), 3072); note(sum(bytes, 3072));
    for (i = 0; i < 4096; i++) bytes[i] = 0xCC;
    moved(0x46, PLACE(0, 0, 6), 100); *(long *)(bytes + 22) = 0; note(sum(bytes, 1024));
    moved(0x46, PLACE(0, 0, 6), 1500); *(long *)(bytes + 22) = 0; note(sum(bytes, 2048));
    moved(0x46, PLACE(76, 1, 8), 1024);

    step(2); /* Writing, and the files see it. */
    moved(0x46, PLACE(0, 1, 4), 1024);
    for (i = 0; i < 8; i++) bytes[i] = 'z';
    moved(0x45, PLACE(0, 1, 4), 1024);
    file = CALL(0x3D, LONG("B:\\ONE.TXT"), 0); note(file);
    note(CALL(0x3F, file, LONG(sector), LONG(12))); note(shut(file));
    for (i = 0; i < 12; i += 4) note(*(long *)(sector + i));
    note(raw(11, sector)); note(sum(sector, 1024));
    moved(0x41, PLACE(0, 1, 4), 1024); bytes[0] = 1; moved(0x41, PLACE(0, 1, 4), 1024);

    step(3); /* The head, and the drive. */
    moved(0x40, PLACE(10, 0, 1), 0); moved(0x47, 0, 0); moved(0x4A, PLACE(0, 0, 1), 0);
    moved(0x44, 0, 0); moved(0x4E, 0, 0);
    moved(0x46, PLACE(0, 1, 4), 1024); moved(0x40, PLACE(10, 0, 1), 0); moved(0x44, 0, 0); moved(0x4A, PLACE(10, 1, 1), 0);
    moved(0x47, 0, 0); moved(0x44, 0, 0);

    step(4); /* What is not there. */
    moved(0x46, PLACE(0, 0, 9), 1024);
    moved(0x46, PLACE(0, 0, 0), 1024);
    moved(0x46, PLACE(77, 0, 1), 1024);
    moved(0x46, PLACE(0, 0, 1) - 0x01000000L, 512);
    note(iocs(0x46, 0x9370, PLACE(0, 0, 1), 1024, bytes));
    note(iocs(0x4E, 0x9370, 0, 0, bytes));
    note(iocs(0x46, 0x9270, PLACE(0, 0, 1), 1024, bytes));
    note(iocs(0x4E, 0x9270, 0, 0, bytes));
    finish();
    return 0;
}
