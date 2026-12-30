#define MARKER 0x41485233 /* AHR3 */
#define mailbox mailbox_unused
#include "common.h"
#undef mailbox
static long mb[400];
#define T(v) do { long v_ = (v); note(0x7A000000+__COUNTER__); note(v_); } while (0)
static int usual;
static int chain(void){unsigned long m=W32(0x1C04);int c=0;while(m&&c<200){c++;m=((unsigned long*)m)[3];}return c;}
static long full(long r){return ((unsigned long)r>>24)==0x81?0x46554C4C:r;}
static long ex(int mode,const void*n,const void*c,const void*e){unsigned short a[7];a[0]=mode;a[1]=(unsigned long)n>>16;a[2]=(unsigned long)n;a[3]=(unsigned long)c>>16;a[4]=(unsigned long)c;a[5]=(unsigned long)e>>16;a[6]=(unsigned long)e;mb[0]=0;W32(0xFF0)=(unsigned long)mb;exec_call(a,14);return full(regs[0]);}
static unsigned char cl[300];
static long run(const char*s){int i;for(i=0;s[i];i++)cl[i+1]=s[i];cl[0]=i;cl[i+1]=0;return ex(0,"KID.X",cl,0);}
#define P(cmd) do{int i_;T(run(cmd));for(i_=1;i_<=mb[0];i_++)note(mb[i_]);}while(0)
static void st(void){int i;for(i=0;i<14;i++){long h=CALL(0x44,0,i);note(h<0?h:(h&0x80)?h:1);}note(chain()-usual);note(dos(0x51,0,0)-16==me);}
#define S() T(0);st()
static long sz(const char*n){long h=CALL(0x3D,LONG(n),0),r;if(h<0)return h;r=CALL(0x42,h,LONG(0L),2);CALL(0x3E,h);return r;}
static unsigned long last(int up){unsigned long m=me,o[40];int c=0;while(m&&c<40){o[c++]=m;m=((unsigned long*)m)[3];}return o[up];}
static char nm[300];static unsigned char ln[300];
static void two(const char*s){int i;for(i=0;i<300;i++){nm[i]=0x5A;ln[i]=0x5B;}for(i=0;s[i];i++)nm[i]=s[i];nm[i]=0;note(ex(2,nm,ln,0));note(*(long*)nm);note(((long*)nm)[1]);note(((long*)nm)[2]);note(*(long*)ln);note(((long*)ln)[1]);}
#define T2(s) T(1);two(s)
/* As the reviewer wrote it. */
int main(void){long h,o,r;
 me=dos(0x51,0,0)-16;CALL(0x0E,2);CALL(0x39,LONG("\\AM"));CALL(0x3B,LONG("\\AM"));
 put("KID.X",child_x,child_end-child_x);put("DATA","0123456789abcdef",16);usual=chain();
 T(CALL(0x3D,LONG("DATA"),0));S();
 /* stays with a handle and two blocks; its block is freed; the next child lies there */
 P("oaaK");S();T(CALL(0x49,LONG(last(1)+16)));S();P("q");S();P("dq");S();P("oq");S();
 T(CALL(0x49,LONG(0L)));S();CALL(0x3E,6);S();
 { /* what stays is freed from the top down */ int c;for(c=0;c<8&&chain()>usual;c++){unsigned long m=me;while(((unsigned long*)m)[3])m=((unsigned long*)m)[3];T(CALL(0x49,LONG(m+16)));} }S();
 P("oKK");S();P("ooK");S();P("coq");S();for(h=5;h<14;h++)CALL(0x3E,h);
 { int c;for(c=0;c<8&&chain()>usual;c++){unsigned long m=me;while(((unsigned long*)m)[3])m=((unsigned long*)m)[3];CALL(0x49,LONG(m+16));} }S();
 /* a child turns handle 1 to a file and ends, or stays */
 o=CALL(0x45,1);T(o);P("w1q");S();T(CALL(0x40,1,LONG("PP"),LONG(2L)));T(CALL(0x46,o,1));T(sz("KOUT"));S();
 P("w1K");S();T(CALL(0x40,1,LONG("PP"),LONG(2L)));T(CALL(0x46,o,1));for(h=6;h<14;h++)if(h!=o)CALL(0x3E,h);T(sz("KOUT"));S();
 /* a child uses its parent's redirection */
 h=CALL(0x3C,LONG("RR"),0x20);T(CALL(0x46,h,1));CALL(0x3E,h);P("dq");T(CALL(0x40,1,LONG("PP"),LONG(2L)));S();T(CALL(0x46,o,1));T(sz("RR"));
 CALL(0x39,LONG("A-B"));CALL(0x39,LONG("DIR"));put("A-B\\KID.X",child_x,8);
 T2("A-B\\KID");T2("/AM/KID");T2("\\AM\\KID/x y");T2("KID/-x");T2("KID\t/a");T2("KID -a/b");T2("KID.X-a");T2("DIR/w");T2("-KID");T2("/KID");T2("KID*");T2("K\"ID");T2("KID a?b*");
 finish();}
