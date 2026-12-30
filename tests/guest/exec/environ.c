/* _SETENV, and the second numbers of the calls that Human68k 3 has from $FF80:
 * there, all 48 vectors from $FF80 are those from $FF50. */
#define MARKER 0x454E5653 /* ENVS */
#define TABLE 20000
#include "common.h"

static void step(int number) { note(0x53540000 + number); }
static unsigned char block[256], text[600];

static void show(int length)
{
    int i;
    for (i = 0; i < length; i += 4) note(*(long *)(block + i));
}

static void fresh(long size, const char *what, int count)
{
    int i;
    for (i = 0; i < 256; i++) block[i] = 0xAA;
    *(long *)block = size;
    for (i = 0; i < count; i++) block[4 + i] = what[i];
}

static void set(const char *name, const char *value)
{
    note(CALL(0x52, LONG(name), LONG(block), LONG(value)));
    show(64);
}

int main(void)
{
    static const char two[] = "PATH=A:\\;B:\\\0temp=C:\\\0";
    int i;

    W32(0xFE4) = (unsigned long)table;
    W32(0xFE8) = sizeof table;

    step(2); /* add, replace, take away */
    fresh(64, two, sizeof two);
    set("NEW", "1"); set("NEW", "22"); set("PATH", "X"); set("path", "Y"); set("temp", "longer value"); set("NEW", ""); set("NEW", 0); set("none", 0);
    set("PATH", 0); set("temp", 0); set("path", 0); set("", "z"); set("A=B", "c"); set("SP ACE", " v ");
    step(3); /* no room */
    fresh(32, two, sizeof two);
    set("NEW", "1"); set("NEW", "12"); set("NEW", "123"); set("PATH", "A:\\;B:\\;C"); set("temp", "");
    fresh(8, "\0", 1); set("A", ""); set("A", "1"); set("A", 0); set("AB", "1");

    step(4); /* long values */
    fresh(256, "\0", 1);
    for (i = 0; i < 300; i++) text[i] = 'a' + i % 26;
    text[240] = 0; set("L", (char *)text);
    note(CALL(0x53, LONG("L"), LONG(block), LONG(text + 301))); note(text[301] << 8 | text[302]); /* a value of 300 bytes stops M0 */
    step(5); /* its own, which 0 names */
    note(CALL(0x52, LONG("XNRTEST"), LONG(0L), LONG("own"))); note(CALL(0x53, LONG("XNRTEST"), LONG(0L), LONG(text))); note(*(long *)text);
    note(CALL(0x83, LONG("XNRTEST"), LONG(0L), LONG(text + 8))); note(*(long *)(text + 8));
    note(CALL(0x52, LONG("XNRTEST"), LONG(0L), LONG(0L))); note(CALL(0x53, LONG("XNRTEST"), LONG(0L), LONG(text)));
    note(CALL(0x82, LONG("XNRTEST"), LONG(0L), LONG("v"))); note(CALL(0x83, LONG("XNRTEST"), LONG(0L), LONG(text))); note(*(long *)text);
    step(6); /* the current process by both numbers */
    note(CALL(0x51, 0) == CALL(0x81, 0));
    note(CALL(0x50, LONG(CALL(0x51, 0))) == CALL(0x51, 0));
    step(7); /* _CHANGE_PR, with no other task */
    note(CALL(0xFF, 0)); note(CALL(0xFF, 0));
    finish();
    return 0;
}
