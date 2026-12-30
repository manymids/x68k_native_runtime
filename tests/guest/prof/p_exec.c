/* Load and run P_CHILD.X. The child's own loop must count as guest. */
#include <x68k/dos.h>

int main(void)
{
    struct dos_comline cmd;
    int rc;

    cmd.len = 0;
    cmd.buffer[0] = 0;
    rc = _dos_exec2(0, "pchild.x", (const char *)&cmd, 0);
    if (rc < 0)
        _dos_print("EXEC-ERR\r\n");
    else
        _dos_print("EXEC-OK\r\n");
    return 0;
}
