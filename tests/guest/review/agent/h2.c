#define MARKER 0x41485232 /* AHR2 */
#include "common.h"
#define T(v) do { long v_ = (v); note(0x7A000000+__COUNTER__); note(v_); } while (0)
static unsigned char a[60],b[60],buf[100];
static long sz(const char*n){long h=CALL(0x3D,LONG(n),0),r;if(h<0)return h;r=CALL(0x42,h,LONG(0L),2);CALL(0x3E,h);return r;}
static long nm(void){return (a[30]<<16)|(a[31]<<8)|a[32];}
#define F1(p,w) CALL(0x4E,LONG(a),LONG(p),w)
#define FN() CALL(0x4F,LONG(a))
#define DEL(x) CALL(0x41,LONG(x))
/* Without what depends on the order of a disk, and on M0 writing back the old name of a file renamed while open. */
int main(void){long h,o,k,r;int i,n;char m[4];
 CALL(0x0E,2);CALL(0x39,LONG("\\AL"));CALL(0x3B,LONG("\\AL"));
 m[0]='F';m[3]=0;m[2]=0;for(i=0;i<9;i++){m[1]='0'+i;put(m,"x",1);}
 /* files come and go during a search */
 r=F1("*.*",0x20);T(nm());DEL("F0");r=FN();T(nm());DEL("F2");DEL("F3");r=FN();T(r);T(nm());put("F9","x",1);n=0;while(FN()>=0)n++;T(n);T(nm());T(FN());T(FN());
 DEL("F1");DEL("F4");DEL("F5");DEL("F6");DEL("F7");DEL("F8");DEL("F9");
 /* handle 1 as a file */
 o=CALL(0x45,1);h=CALL(0x3C,LONG("OUT"),0x20);T(h);T(CALL(0x46,h,1));CALL(0x3E,h);T(CALL(0x40,1,LONG("abc"),LONG(3L)));CALL(0x09,LONG("print"));CALL(0x02,'c');
 k=CALL(0x45,1);T(k);T(CALL(0x40,k,LONG("KK"),LONG(2L)));CALL(0x3E,k);T(CALL(0x42,1,LONG(0L),1));T(CALL(0x44,0,1));T(CALL(0x40,2,LONG(""),LONG(0L)));
 T(CALL(0x46,o,1));T(sz("OUT"));
 T(CALL(0x44,0,1));T(CALL(0x3E,1));T(CALL(0x44,0,1));T(CALL(0x40,1,LONG("q"),LONG(1L)));T(CALL(0x45,1));T(CALL(0x46,o,1));T(CALL(0x40,1,LONG(""),LONG(0L)));
 DEL("OU3");
 finish();}
