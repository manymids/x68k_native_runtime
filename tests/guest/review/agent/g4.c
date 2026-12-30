#define MARKER 0x41475234
#ifndef STOP
#define STOP 9999
#endif
static void finish(void);
#define mailbox mailbox_unused
#include "common.h"
#undef mailbox
static long mb[400];
#define T(v) do { int t_ = __COUNTER__; long v_; if (t_ == STOP) finish(); v_ = (v); note(0x7A000000+t_); note(v_); } while (0)
static int chain(void){unsigned long m=W32(0x1C04);int c=0;while(m&&c<200){c++;m=((unsigned long*)m)[3];}return c;}
static long full(long r){return ((unsigned long)r>>24)==0x81?0x46554C4C:r;}
static long ex(int mode,const void*n,const void*c,const void*e){unsigned short a[7];a[0]=mode;a[1]=(unsigned long)n>>16;a[2]=(unsigned long)n;a[3]=(unsigned long)c>>16;a[4]=(unsigned long)c;a[5]=(unsigned long)e>>16;a[6]=(unsigned long)e;mb[0]=0;W32(0xFF0)=(unsigned long)mb;exec_call(a,14);return full(regs[0]);}
static int usual;
#define P(cmd) do{int i_;T(run(cmd));for(i_=1;i_<=mb[0];i_++)note(mb[i_]);}while(0)
static unsigned char cl[300];
static long run(const char*s){int i;for(i=0;s[i];i++)cl[i+1]=s[i];cl[0]=i;cl[i+1]=0;return ex(0,"KID.X",cl,0);}
static void st(void){int i,n=0;for(i=0;i<31;i++){long h=CALL(0x44,0,i);note(h<0?h:1);}note(chain()-usual);note(dos(0x51,0,0)-16==me);note(dos(0x4D,0,0));}
#define S() T(0);st()
static char nm[300];static unsigned char ln[300];
static void two(const char*s){int i;for(i=0;i<300;i++){nm[i]=0x5A;ln[i]=0x5B;}for(i=0;s[i];i++)nm[i]=s[i];nm[i]=0;note(ex(2,nm,ln,0));note(*(long*)nm);note(((long*)nm)[1]);note(((long*)nm)[2]);note(*(long*)ln);note(((long*)ln)[1]);note(((long*)ln)[2]);}
#define T2(s) T(1);two(s)

static unsigned char f[60000];static void w4(long at,unsigned long v){f[at]=v>>24;f[at+1]=v>>16;f[at+2]=v>>8;f[at+3]=v;}static void w2(long at,unsigned v){f[at]=v>>8;f[at+1]=v;}
static void hdr(int mode,long base,long entry,long text,long data,long bss,long rel,long sym){int i;for(i=0;i<64;i++)f[i]=0;f[0]='H';f[1]='U';f[3]=mode;w4(4,base);w4(8,entry);w4(12,text);w4(16,data);w4(20,bss);w4(24,rel);w4(28,sym);}
static unsigned long child;
static long cs(unsigned char*p,long n,long base){unsigned long a=0;while(n-->0)a=a*33+*p++;return a;}
static void ld(const char*name,long len,long image){unsigned short four[3];unsigned long*b;long r,i;CALL(0x41,LONG(name));put(name,f,len);
 r=ex(1,name,"\001q",0);note(r<0||r==0x46554C4C?r:1);if(r<0||r==0x46554C4C){note(chain()-usual);note(dos(0x51,0,0)-16==me);return;}
 child=dos(0x51,0,0)-16;b=(unsigned long*)child;note(r-child);note(b[2]==W32(0x1C00));note(b[2]-child<0x8000?b[2]-child:0);note(child>0x180000);note(b[12]-child);note(b[13]-child);note(b[14]-child);
 for(i=0;i<image;i+=2){unsigned char*p=(unsigned char*)(child+0x100+i);} /* longs that name places are taken from the child */
 {unsigned long a=0;for(i=0;i+3<image;i+=4){unsigned long v=*(unsigned long*)(child+0x100+i);if(v>=child&&v<child+0x100000)v-=child;a=a*33+v;}note(a);}
 four[0]=4;four[1]=r>>16;four[2]=r;exec_call(four,6);note(regs[0]);note(chain()-usual);note(dos(0x51,0,0)-16==me);}
#define L(n,len,im) do{int t_=__COUNTER__;if(t_==STOP)finish();note(0x7A000000+t_);ld(n,len,im);}while(0)
#define CODE() do{w2(64,0x3F3C);w2(66,0x42);w2(68,0xFF4C);w2(70,0);}while(0)
int main(void){long i,n;
 W32(0xfe4)=(unsigned long)table;W32(0xfe8)=8000;me=dos(0x51,0,0)-16;CALL(0x0E,2);CALL(0x39,LONG("\\AI"));CALL(0x3B,LONG("\\AI"));
 usual=chain();
 /* many relocations: 5000 longs */
 n=20000;hdr(0,0,0,n+8,0,0x30000,10000,0);CODE();for(i=0;i<5000;i++){w4(72+i*4,i*4);w2(72+n+i*2,i?4:8);}L("MANY.X",72+n+10000,n+8);
 hdr(0,0x1234,0x1234,n+8,0,2,10000,0);CODE();for(i=0;i<5000;i++)w4(72+i*4,0x1234+i*4);L("BASE.X",72+n+10000,n+8);
 hdr(2,0,0,n+8,0,2,10000,0);CODE();L("TOP.X",72+n+10000,n+8);
 /* word relocations: value is checked as base's low word */
 hdr(0,0,0,16,0,0,4,0);CODE();w4(72,0x11110000);w4(76,0x22223333);w2(80,9);w2(82,5);L("WORD.X",84,0);
 /* text, data, BSS of odd and zero sizes */
 hdr(0,0,0,9,0,3,0,0);CODE();f[72]=7;L("ODD.X",73,8);hdr(0,0,0,9,3,3,0,0);L("ODD2.X",76,8);hdr(0,0,0,8,0,0,0,0);L("SMALL.X",72,8);
 hdr(0,0,0,8,0,0,0,30);L("SYMCUT.X",72,8);hdr(0,0,0,8,0,0x100000,0,0);L("BSSBIG.X",72,0x8000);hdr(0,0,0,8,0,0x7FFFFFFF,0,0);L("BSSHUGE.X",72,8);
 hdr(0,0,0,12,0,0,2,0);w4(72,0);w2(76,8);L("REL4.X",78,12);
 hdr(0,0,0,12,0,0,6,0);w2(76,1);w4(78,8);L("RELL.X",82,12);
 for(i=1;i<5;i++){hdr(i,0,0,8,0,4,0,0);L("MODE.X",72,8);}hdr(0x80,0,0,8,0,4,0,0);L("MODE.X",72,8);hdr(0xFF,0,0,8,0,4,0,0);L("MODE.X",72,8);
 /* R files */
 for(i=0;i<60000;i++)f[i]=i*3;w2(0,0x3F3C);w2(2,0x43);w2(4,0xFF4C);L("BIG.R",32768,32768);L("BIG.R",50001,50000);w2(0,0x3F3C);L("TWO.R",6,4);f[0]=0;
 /* stay */
 CALL(0x41,LONG("BIG.R"));CALL(0x41,LONG("MANY.X"));CALL(0x41,LONG("BASE.X"));CALL(0x41,LONG("TOP.X"));
 put("KID.X",child_x,child_end-child_x);put("DATA","0123456789abcdef",16);T(CALL(0x3D,LONG("DATA"),0));
 P("oK");S();{long v=0;T(CALL(0x3F,6,LONG(&v),LONG(4L)));T(v);}P("aaAK");S();P("Z");S();P("gK");S();
 {unsigned long m=me;int c=0;T(0);while(m&&c++<20){unsigned long*b=(unsigned long*)m;note(b[2]-m);note(b[1]==me?1:b[1]==(me|0xFF000000)?2:b[1]>>24);m=b[3];}}
 T(CALL(0x49,LONG(0L)));S();
 P("L");S();
 finish();}
