/* User-mode RESET. Vector 8 is 0, so this is a privilege violation. */
    .text
    .even
    .globl _start
_start:
    reset
