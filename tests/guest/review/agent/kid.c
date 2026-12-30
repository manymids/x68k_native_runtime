/* Child: the letters of its command line are done one after another. */
#define W32(a) (*(volatile unsigned long *)(a))
typedef unsigned long u; 
__asm__(".text\n.globl _start\n_start: move.l %a3,-(%sp)\n move.l %a2,-(%sp)\n move.l %a1,-(%sp)\n move.l %a0,-(%sp)\n bsr cmain\n1: bra 1b\n"
"dosc: move.l 4(%sp),%d0\n lea 2f(%pc),%a0\n move.w %d0,(%a0)\n move.l %a6,-(%sp)\n move.l %sp,%a6\n movem.l %d2-%d7/%a2-%a5,-(%sp)\n move.l 12(%a6),%a1\n move.l 16(%a6),%d1\n suba.l %d1,%sp\n move.l %sp,%a0\n lsr.l #1,%d1\n bra 4f\n3: move.w (%a1)+,(%a0)+\n4: dbra %d1,3b\nmove.l %a6,5f\n2: .short 0xFF00\n move.l 5f,%a6\n lea -40(%a6),%sp\n movem.l (%sp)+,%d2-%d7/%a2-%a5\n move.l (%sp)+,%a6\n rts\n 5: .long 0\n .globl kend\n");
extern long dosc(int op,const void*,long);
static long cl(int op,const u*v,int n){unsigned short w[10];int i;for(i=0;i<n;i++)w[i]=v[i];return dosc(0xFF00|op,w,n*2);}
#define CALL(op,...) cl(op,(u[]){__VA_ARGS__},sizeof((u[]){__VA_ARGS__})/sizeof(u))
#define LONG(x) ((u)(x)>>16),((u)(x)&0xFFFF)
extern char _end[];
void cmain(u*block,u end,unsigned char*cmd,u env){long*m=*(long**)0xFF0;long k=*m;int i,n=cmd[0];unsigned char*c=cmd+1;long h=0;
#define N(v) do{long v_=(v);if(m[0]<390)m[++m[0]]=v_;}while(0)
 N(0x4B494400|c[0]);N(CALL(0x4A,LONG(block+4),LONG((u)_end-(u)block-16)));
 for(i=0;i<n;i++)switch(c[i]){
 case 'l':N(n);N(c[n]);{long s=0;int j;for(j=0;j<n;j++)s=s*31+c[j];N(s);}break;
 case 'e':N(env&&env<0x200000?*(u*)env:env);if(env&&env<0x200000)N(((u*)env)[1]);break;
 case 'o':h=CALL(0x3D,LONG("DATA"),0);N(h);break;
 case 'd':N(CALL(0x45,5));break;
 case 'c':N(CALL(0x3E,5));break;
 case 'C':N(CALL(0x3E,6));break;
 case 'r':{long v=0;N(CALL(0x3F,5,LONG(&v),LONG(3L)));N(v);}break;
 case 'w':h=CALL(0x3C,LONG("KOUT"),0x20);N(h);N(CALL(0x40,h,LONG("abc"),LONG(3L)));break;
 case '1':N(CALL(0x46,h,1));break;
 case '2':N(CALL(0x46,h,20));break;
 case 'a':h=CALL(0x48,LONG(0x200L));N(h>0);break;
 case 'A':N(CALL(0x58,0x8000,LONG(0x100L),LONG((u)block[1]))>0);break;
 case 'p':N(CALL(0x51)-(u)block);break;
 case 'K':CALL(0x31,LONG(0x300L),0x8001);break;
 case 'L':CALL(0x31,LONG(0x100000L),3);break;
 case 'M':CALL(0x31,LONG(0xFFFFFFFFL),4);break;
 case 'Z':CALL(0x31,LONG(0L),5);break;
 case 'x':CALL(0x4C,0xFFFE);break;
 case 'y':CALL(0x4C,0x8000);break;
 case 'q':CALL(0x00);break;
 case 'g':{unsigned char sub[64];int j;sub[0]=n-i-1;for(j=0;j<n-i-1;j++)sub[j+1]=c[i+1+j];sub[j+1]=0;{unsigned short a[7];u nm=(u)"KID.X";a[0]=0;a[1]=nm>>16;a[2]=nm;a[3]=(u)sub>>16;a[4]=(u)sub;a[5]=a[6]=0;N(dosc(0xFF4B,a,14));N(CALL(0x4D));}}i=n;break;
 case 'f':N(CALL(0x49,LONG(block[1]+16))&0);break;
 }
 CALL(0x4C,0x77);}
