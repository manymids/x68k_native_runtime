#define MARKER 0x41475237
#include "common.h"
#define T(v) do { long v_ = (v); note(0x7A000000+__COUNTER__); note(v_); } while (0)
static unsigned char a[60],b[60];
int main(void){int i,j,n=0;long r;char nm[3];
 CALL(0x0E,2);CALL(0x39,LONG("\\AJ"));CALL(0x3B,LONG("\\AJ"));nm[0]='F';nm[2]=0;
 for(i=0;i<9;i++){nm[1]='0'+i;put(nm,"x",1);}
 /* for each file of a search, look at it ten times by its name */
 r=CALL(0x4E,LONG(a),LONG("*.*"),0x20);
 while(r>=0&&n<40){n++;T(a[30]<<8|a[31]);for(j=0;j<10;j++)CALL(0x4E,LONG(b),LONG("F8"),0x20);r=CALL(0x4F,LONG(a));}
 T(r);T(n);
 T(CALL(0x43,LONG("F0"),0x21));T(CALL(0x56,LONG("F0"),LONG("G0")));T(CALL(0x43,LONG("F0"),0x20));T(CALL(0x43,LONG("G0"),0x20));
 T(CALL(0x43,LONG("F1"),0x24));T(CALL(0x41,LONG("F1")));T(CALL(0x43,LONG("F1"),0x20));
 T(CALL(0x43,LONG("F2"),0x22));T(CALL(0x41,LONG("F2")));T(CALL(0x43,LONG("F2"),0x20));
 CALL(0x39,LONG("DD"));CALL(0x3B,LONG("DD"));T(CALL(0x3A,LONG("\\AJ\\DD")));T(CALL(0x3A,LONG("\\AJ")));CALL(0x3B,LONG("\\AJ"));
 T(CALL(0x41,LONG("DD")));T(CALL(0x3C,LONG("DD"),0x20));T(CALL(0x3D,LONG("DD"),0));T(CALL(0x3D,LONG("DD"),1));T(CALL(0x3A,LONG("F3")));T(CALL(0x39,LONG("F3")));T(CALL(0x3B,LONG("F3")));T(CALL(0x5B,LONG("F3"),0x20));
 T(CALL(0x43,LONG("F3"),0x21));T(CALL(0x3D,LONG("F3"),1));T(CALL(0x3C,LONG("F3"),0x20));T(CALL(0x41,LONG("F3")));
 finish();}
