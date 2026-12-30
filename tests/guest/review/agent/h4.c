#define MARKER 0x41485234
#include "common.h"
#define T(v) do { long v_ = (v); note(0x7A000000+__COUNTER__); note(v_); } while (0)
static long sz(const char*n){long h=CALL(0x3D,LONG(n),0),r;if(h<0)return h;r=CALL(0x42,h,LONG(0L),2);CALL(0x3E,h);return r;}
/* Without files renamed while open: M0 writes the old name back at the close. */
int main(void){long h,i,o;
 CALL(0x0E,2);CALL(0x39,LONG("\\AN"));CALL(0x3B,LONG("\\AN"));
 for(i=0;i<5;i++){T(CALL(0x3E,i));T(CALL(0x44,0,i));T(CALL(0x40,i,LONG(""),LONG(0L)));T(h=CALL(0x3C,LONG("X"),0x20));CALL(0x3E,h);}
 /* the usual way to send output to a file and back */
 o=CALL(0x45,1);h=CALL(0x3C,LONG("OUT"),0x20);T(CALL(0x46,h,1)>=0);T(CALL(0x3E,h));CALL(0x09,LONG("one"));T(CALL(0x3E,1));CALL(0x09,LONG("two"));T(CALL(0x40,1,LONG(""),LONG(0L)));T(sz("OUT"));T(CALL(0x44,0,1));
 T(CALL(0x46,o,1)>=0);T(CALL(0x44,0,1));
 finish();}
