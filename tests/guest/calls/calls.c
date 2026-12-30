typedef unsigned long u32; typedef unsigned short u16; typedef unsigned char u8;
static void put(int c){__asm__ volatile("move.w %0,%%d1\n\tmoveq #0x20,%%d0\n\ttrap #15"::"d"(c):"d0","d1","a0","cc","memory");}
static void str(const char*s){while(*s)put(*s++);}
static void hex(u32 v,int n){while(n--)put("0123456789ABCDEF"[(v>>(n*4))&15]);}
static void show(const char*n,u32 v){str(n);put('=');hex(v,8);str(" ");}
extern u32 dos(u32 op,void*args,u32 bytes); extern u32 iocs(u32 n);
__asm__(".text\n.global dos\ndos:\n movem.l %d2-%d7/%a2-%a6,-(%sp)\n move.l 48(%sp),%d0\n move.w %d0,1f\n move.l 52(%sp),%a0\n move.l 56(%sp),%d1\n move.l %sp,%a3\n sub.l %d1,%sp\n move.l %sp,%a1\n bra 3f\n2: move.b (%a0)+,(%a1)+\n3: dbra %d1,2b\n1: .dc.w 0x4e71\n move.l %a3,%sp\n movem.l (%sp)+,%d2-%d7/%a2-%a6\n rts\n"
".global iocs\niocs:\n movem.l %d2-%d7/%a2-%a6,-(%sp)\n move.l 48(%sp),%d0\n moveq #-1,%d1\n trap #15\n movem.l (%sp)+,%d2-%d7/%a2-%a6\n rts\n");
static u8 buf[1200] __attribute__((aligned(16)));
static void dump(u8*p,int n){int i;for(i=0;i<n;i+=4){u32 v=*(u32*)(p+i);if(v!=0xAAAAAAAA){put('+');hex(i,3);put(':');hex(v,8);put(' ');}}str("\r\n");}
int main(int c,char**v){u32 a[4];u32 pdb,m,x;int i,k=c>1?v[1][0]:'0';
 pdb=dos(0xFF51,a,0);
 if(k=='0'){ show("romver",iocs(0x8F)); show("pdb",pdb);
  *(u16*)a=0;*(u32*)((u8*)a+2)=1000; show("smalloc0",m=dos(0xFFAD,a,6)); show("mcb",*(u32*)(m-16));show("",*(u32*)(m-12));show("",*(u32*)(m-8));show("",*(u32*)(m-4));
  a[0]=m; show("smfree",dos(0xFFAE,a,4));
  *(u16*)a=2;*(u32*)((u8*)a+2)=1000; show("smalloc2",m=dos(0xFFAD,a,6));
  a[0]=m; show("mfree",dos(0xFF49,a,4));
  *(u16*)a=0;*(u32*)((u8*)a+2)=0xFFFFFF; show("smallocbig",dos(0xFFAD,a,6));
  a[0]=0xFFFFFF; show("mallocbig",dos(0xFF48,a,4));
  a[0]=1000; show("malloc",m=dos(0xFF48,a,4)); a[0]=m; show("smfree",dos(0xFFAE,a,4)); show("again",dos(0xFFAE,a,4)); show("mfree",dos(0xFF49,a,4));
  a[0]=0; show("smfree0",dos(0xFFAE,a,4));
  for(i=0;i<6;i++){static const u16 md[6]={1,2,3,0x8002,0x100,4};*(u16*)a=md[i];*(u32*)((u8*)a+2)=100;*(u32*)((u8*)a+6)=pdb-16;hex(md[i],4);show("",m=dos(0xFFAD,a,10));*(u16*)a=md[i];show("m2",x=dos(0xFF58,a,10));a[0]=m;dos(0xFF49,a,4);a[0]=x;dos(0xFF49,a,4);}
  a[0]=0; show("mfree0",dos(0xFF49,a,4)); for(;;);}
 else { for(i=0;i<1200;i++)buf[i]=0xAA;
  u8*b=(u8*)(((u32)buf+15)&~15);
  show("buf",(u32)b); show("pdb",pdb); str("\r\n");
  str("O "); dump((u8*)pdb-16,132);
  static u8 was[272]; for(i=0;i<272;i++)was[i]=((u8*)pdb-16)[i];
  a[0]=(u32)b+(k=='2'?16:0); x=dos(0xFF26,a,4); *(u16*)a=0xFFF0; show("f0",dos(0xFF35,a,2)); *(u16*)a=0xFFF1; show("f1",dos(0xFF35,a,2)); *(u16*)a=0xFFF2; show("f2",dos(0xFF35,a,2)); show("ret",x); str("\r\n"); show("pdbnow",dos(0xFF51,a,0)); str("\r\nbuf "); dump(b-0,560); str("changed "); for(i=0;i<272;i++)if(was[i]!=((u8*)pdb-16)[i]){hex(i,3);put(':');hex(((u8*)pdb-16)[i],2);put(' ');}
  a[0]=100; show("malloc",m=dos(0xFF48,a,4)); if(!(m&0x80000000))show("owner",*(u32*)(m-12)); 
  str("\r\nEND\r\n"); for(;;); if(k=='3'){ a[0]=pdb; x=dos(0xFF26,a,4); show("back",x); show("pdbnow",dos(0xFF51,a,0)); str("\r\nold "); dump((u8*)pdb-16,272);} }
 str("\r\nend\r\n"); return 0;}
