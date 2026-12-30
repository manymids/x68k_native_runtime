#define MARKER 0x41485231 /* AHR1 */
#include "common.h"
#define T(v) do { long v_ = (v); note(0x7A000000+__COUNTER__); note(v_); } while (0)
static unsigned char a[60],b[60],buf[100];
static long A(const char*n){return CALL(0x43,LONG(n),0xFFFF);}
static long rd(long h){long v=0;long r=CALL(0x3F,h,LONG(&v),LONG(4L));return r<0?r:v;}
static long wr(long h,const char*s,long n){return CALL(0x40,h,LONG(s),LONG(n));}
static long sz(const char*n){long h=CALL(0x3D,LONG(n),0),r;if(h<0)return h;r=CALL(0x42,h,LONG(0L),2);CALL(0x3E,h);return r;}
#define REN(x,y) CALL(0x56,LONG(x),LONG(y))
#define DEL(x) CALL(0x41,LONG(x))
#define CH(x,v) CALL(0x43,LONG(x),v)
#define MK(x) CALL(0x39,LONG(x))
#define RM(x) CALL(0x3A,LONG(x))
#define CD(x) CALL(0x3B,LONG(x))
static long cwd(void){((long*)buf)[0]=((long*)buf)[1]=0;CALL(0x47,0,LONG(buf));return ((long*)buf)[0]^((long*)buf)[1]*31;}
/* Without what _CURDIR says after the current folder got another name. */
int main(void){long h,g,k,r;int n;
 CALL(0x0E,2);
 /* attributes go with a folder at the top of the drive, and one below */
 MK("\\TT");put("\\TT\\S","s",1);put("\\TT\\H","h",1);CH("\\TT\\S",0x24);CH("\\TT\\H",0x22);
 T(REN("\\TT","\\UU"));T(A("\\UU\\S"));T(A("\\UU\\H"));T(DEL("\\UU\\S"));T(MK("\\TT"));put("\\TT\\S","s",1);T(A("\\TT\\S"));T(DEL("\\TT\\S"));T(RM("\\TT"));
 CH("\\UU\\S",0x20);CH("\\UU\\H",0x20);DEL("\\UU\\S");DEL("\\UU\\H");T(RM("\\UU"));
 T(MK("\\AK"));T(CD("\\AK"));
 MK("T");put("T\\S","s",1);CH("T\\S",0x24);T(REN("T","U"));T(A("U\\S"));CH("U\\S",0x20);DEL("U\\S");RM("U");
 /* a folder made again after one with attributes; a file too */
 MK("D");T(CH("D",0x12));T(A("D"));T(RM("D"));T(MK("D"));T(A("D"));T(REN("D","E"));T(A("E"));CH("E",0x10);T(RM("E"));
 put("F","f",1);CH("F",0x22);T(DEL("F"));put("F","f",1);T(A("F"));CH("F",0x00);T(A("F"));T(REN("F","G"));T(A("G"));T(DEL("G"));
 /* a handle and what is refused */
 h=CALL(0x3C,LONG("RO"),0x21);T(h);T(wr(h,"abcdefgh",8));T(DEL("RO"));T(wr(h,"ij",2));T(CALL(0x42,h,LONG(2L),0));T(rd(h));T(REN("RO","RP"));T(rd(h));T(CALL(0x3E,h));T(sz("RO"));CH("RO",0x20);DEL("RO");
 put("W","0123456789",10);h=CALL(0x3D,LONG("W"),2);T(rd(h));CH("W",0x21);T(DEL("W"));T(rd(h));T(wr(h,"X",1));T(CALL(0x3E,h));CH("W",0x20);
 /* handles below a folder that gets another name */
 MK("P");MK("P\\Q");put("P\\Q\\Z","0123456789ABCDEF",16);h=CALL(0x3D,LONG("P\\Q\\Z"),2);g=CALL(0x45,h);k=CALL(0x3D,LONG("P\\Q\\Z"),0);T(rd(h));T(rd(k));
 T(REN("P","R"));T(rd(h));T(rd(g));T(rd(k));T(wr(h,"!!",2));CALL(0x3E,h);T(wr(g,"??",2));CALL(0x3E,g);T(rd(k));CALL(0x3E,k);T(sz("R\\Q\\Z"));T(sz("P\\Q\\Z"));
 h=CALL(0x3D,LONG("R\\Q\\Z"),2);CH("R\\Q\\Z",0x21);T(REN("R","P"));T(rd(h));T(wr(h,"@",1));CALL(0x3E,h);CH("P\\Q\\Z",0x20);
 h=CALL(0x3D,LONG("P\\Q\\Z"),2);T(DEL("P\\Q\\Z"));T(REN("P","R"));T(rd(h));T(REN("R","P"));
 T(CD("P\\Q"));T(REN("\\AK\\P","\\AK\\R"));T(CALL(0x3C,LONG("NEW"),0x20)>0);CD("\\AK");T(sz("R\\Q\\NEW"));T(sz("P\\Q\\NEW"));
 finish();}
