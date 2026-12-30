/* What a program gets of the standard input of `xnr shell` (W6.4). The first
   letter of the command line says how it asks: `l` lines by _GETS until one is
   empty, `k` one key by _GETC, `p` one key by looking with _INPOUT, `i` one by
   looking with IOCS _B_KEYSNS, `s` looks until one is there and leaves it, `n`
   does nothing. */
#include <x68k/dos.h>
#include <x68k/iocs.h>

int main(int argc, char **argv)
{
    static struct dos_inpptr line;
    int key = 0;

    switch (argc > 1 ? argv[1][0] : 'n') {
    case 'l':
        for (;;) {
            line.max = 80;
            line.buffer[0] = 0;
            if (_dos_gets(&line) <= 0) {
                return 0;
            }
            _dos_print("\r\n[");
            _dos_print(line.buffer);
            _dos_print("]\r\n");
        }
    case 'k':
        key = _dos_getc();
        break;
    case 'p':
        do {
            key = _dos_inpout(0xFF);
        } while (!key);
        break;
    case 's':
        while (!_dos_keysns()) {
        }
        break;
    case 'i':
        while (!_iocs_b_keysns()) {
        }
        key = _iocs_b_keyinp() & 0xFF;
        break;
    }
    _dos_putchar('<');
    _dos_putchar("0123456789abcdef"[key >> 4 & 15]);
    _dos_putchar("0123456789abcdef"[key & 15]);
    _dos_print(">\r\n");
    return 0;
}
