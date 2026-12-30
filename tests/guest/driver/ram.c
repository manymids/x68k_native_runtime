/* Files on the drive of RAMDISK.SYS, from the user's own disk (S4). */
#define MARKER (0x52414D30 + PART) /* RAM1 */
#define TABLE 3000
#include "../exec/common.h"

static unsigned char buffer[3000] __attribute__((aligned(4)));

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

int main(void)
{
    long h, i, sum;

    put(1, CALL(0x0F, 3));
    put(2, CALL(0x36, 3, LONG(buffer)));
    longs(buffer, 2);
    put(3, CALL(0x32, 3, LONG(buffer)));
    longs(buffer, 4);
    note(*(short *)(buffer + 16));
    note(*(long *)(buffer + 18) != 0);
    note(buffer[22]);
    put(4, CALL(0x4E, LONG(buffer), LONG("C:\\*.*"), 0x3F));
    longs(buffer + 26, 6);
    put(5, CALL(0x4F, LONG(buffer)));
    put(6, CALL(0x39, LONG("C:\\SUB")));
    put(7, h = CALL(0x3C, LONG("C:\\SUB\\ONE.TXT"), 0x20));
    for (i = 0; i < sizeof buffer; i++) buffer[i] = i * 13 + (i >> 8);
    for (i = 0; i < 30; i++) CALL(0x40, h, LONG(buffer), LONG(sizeof buffer));
    put(8, CALL(0x3E, h));
    put(9, CALL(0x36, 3, LONG(buffer)));
    longs(buffer, 2);
    put(10, h = CALL(0x3D, LONG("C:\\SUB\\ONE.TXT"), 0));
    for (sum = 0;;) {
        long count = CALL(0x3F, h, LONG(buffer), LONG(777));

        if (count <= 0) {
            put(11, count);
            break;
        }
        while (count--) sum = sum * 31 + buffer[count];
    }
    note(sum);
    put(12, CALL(0x3E, h));
    put(13, CALL(0x56, LONG("C:\\SUB\\ONE.TXT"), LONG("C:\\TWO.TXT")));
    put(14, CALL(0x3A, LONG("C:\\SUB")));
    put(15, CALL(0x17, LONG("C:\\TWO.TXT"), LONG(buffer)));
    longs(buffer, 2);
    put(16, h = CALL(0x3C, LONG("C:\\FULL"), 0x20));
    for (i = sum = 0; i < 200; i++) sum += CALL(0x40, h, LONG(buffer), LONG(sizeof buffer));
    put(17, sum);
    put(18, CALL(0x3E, h));
    put(19, CALL(0x41, LONG("C:\\FULL")));
    put(20, CALL(0x41, LONG("C:\\TWO.TXT")));
    put(21, CALL(0x36, 3, LONG(buffer)));
    longs(buffer, 2);
    finish();
}
