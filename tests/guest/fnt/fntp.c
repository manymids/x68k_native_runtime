#include <x68k/dos.h>
static const unsigned long A[][2]={{0x41,8},{0x41,12},{0x20,8},{0x31,0},{0x7A,8},{0x5C,8},{0x41,6},{0x2422,8},{0xB1,8},{0x141,8}};
static void hx(unsigned long v){static char m[]="00000000 ";int i;for(i=0;i<8;i++){int k=(v>>(28-4*i))&15;m[i]=k<10?'0'+k:'A'+k-10;}_dos_print(m);}
int main(void){int i;for(i=0;i<10;i++){unsigned long a=A[i][0],b=A[i][1],o[4];
 __asm__ volatile("move.l %1,%%d1\n\tmove.l %2,%%d2\n\tmoveq #0x16,%%d0\n\t.short 0x023c\n\t.short 0\n\ttrap #15\n\tmove.w %%sr,%%d3\n\tlea %0,%%a0\n\tmovem.l %%d0-%%d3,(%%a0)":"=m"(o):"m"(a),"m"(b):"d0","d1","d2","d3","a0","cc","memory");
 hx(o[0]);hx(o[1]);hx(o[2]);hx(o[3]&0xFF);_dos_print("\r\n");}
 _dos_print("FNTEND\r\n");return 0;}
