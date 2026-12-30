/* Which addresses answer, from graphic VRAM to the end of the devices: by
 * _BUS_ERR, a byte and a word at each step. What was read is not noted. */
#define MARKER 0x4D415020 /* MAP */
#define TABLE 20000
#include "../exec/common.h"

static long sink;

static void probe(unsigned long from, unsigned long to, unsigned long step)
{
    long before = -99, now;
    unsigned long at;

    for (at = from; at < to; at += step) {
        now = CALL(0xF7, LONG(at), LONG(&sink), 2) << 8 | (CALL(0xF7, LONG(at + 1), LONG(&sink), 1) & 0xFF);
        if (now != before) { note(at); note(now); before = now; }
    }
    note(-1);
}

int main(void)
{
    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;
    probe(0xBFF000, 0xC01000, 0x100);
    probe(0xC00000, 0xE80000, 0x4000);
    probe(0xE80000, 0xE94000, 0x40);
    probe(0xE94000, 0xE9A000, 0x40);
    probe(0xE9A000, 0xEB0000, 0x40);
    probe(0xEB0000, 0xED0000, 0x100);
    probe(0xED0000, 0xF00000, 0x100);
    finish();
    return 0;
}
