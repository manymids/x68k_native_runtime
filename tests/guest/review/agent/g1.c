#define MARKER 0x41475231 /* AGR1 */
#include "common.h"
#define T(v) do { long v_ = (v); note(0x7A000000+__COUNTER__); note(v_); } while (0)
static unsigned char buf[80000], big[80000];
static long sumof(const unsigned char *p, long n){unsigned long a=0,b=0;while(n-->0){a+=*p++;b+=a;}return (b<<8)^a;}
static long mk(const char*n,const char*s,int len,int at){long h=CALL(0x3C,LONG(n),at);if(h<0)return h;CALL(0x40,h,LONG(s),LONG((long)len));return CALL(0x3E,h);}
static long sz(const char*n){long h=CALL(0x3D,LONG(n),0),r;if(h<0)return h;r=CALL(0x42,h,LONG(0L),2);CALL(0x3E,h);return r;}
static long first4(const char*n){long h=CALL(0x3D,LONG(n),0);long v=0;if(h<0)return h;CALL(0x3F,h,LONG(&v),LONG(4L));CALL(0x3E,h);return v;}
static void ls(const char*pat,int attr){long r;int c=0;unsigned long s=0;int i;
 for(i=0;i<60;i++)buf[i]=0;
 r=CALL(0x4E,LONG(buf),LONG(pat),attr);note(r);
 while(r>=0&&c<30){unsigned long k=buf[21];for(i=30;i<53&&buf[i];i++)k=k*131+buf[i];k=k*131+((unsigned long*)(buf+26))[0];s+=k;c++;for(i=30;i<53;i++)buf[i]=0;r=CALL(0x4F,LONG(buf));}
 note(r);note(c);note(s);}
#define LS(p,a) do{note(0x7A000000+__COUNTER__);ls(p,a);}while(0)
/* The reviewer's guest without what XNR refuses: a file made or turned into
   a folder by its attribute, and names NTFS takes for one. */
int main(void){long h,h2,h3,i;
 CALL(0x0E,2);T(CALL(0x39,LONG("\\AG")));T(CALL(0x3B,LONG("\\AG")));
 /* dots and spaces at the end */
 T(mk("FOO","abc",3,0x20));T(mk("FOO.","defgh",5,0x20));T(sz("FOO"));T(sz("FOO."));T(sz("FOO  "));T(sz("FOO.   "));LS("FOO*.*",0x20);LS("FOO.",0x20);
 T(CALL(0x41,LONG("FOO.")));T(CALL(0x41,LONG("FOO")));
 T(mk("A B.TXT","x",1,0x20));T(sz("A B.TXT"));T(mk("C .TXT","xy",2,0x20));T(sz("C .TXT"));T(sz("C.TXT"));LS("C*.*",0x20);T(CALL(0x41,LONG("C .TXT")));T(CALL(0x41,LONG("A B.TXT")));
 T(mk(".ABC","x",1,0x20));T(mk("-A.TXT","x",1,0x20));T(CALL(0x41,LONG("-A.TXT")));T(mk("A'B!.TXT","x",1,0x20));T(CALL(0x41,LONG("A'B!.TXT")));
 T(mk("A..B","x",1,0x20));T(mk("A.B.C","x",1,0x20));
 /* folders renamed */
 T(CALL(0x39,LONG("D1")));T(CALL(0x39,LONG("D2")));T(mk("D1\\F","1234",4,0x20));
 h=CALL(0x3D,LONG("D1\\F"),2);T(h);
 T(CALL(0x56,LONG("D1"),LONG("D3")));T(CALL(0x3F,h,LONG(buf),LONG(4L)));T(CALL(0x3E,h));T(sz("D3\\F"));T(sz("D1\\F"));
 CALL(0x56,LONG("D1"),LONG("D3"));
 T(CALL(0x56,LONG("D3"),LONG("D2\\D4")));T(sz("D2\\D4\\F"));T(sz("D3\\F"));
 T(CALL(0x41,LONG("D2\\D4\\F")));T(CALL(0x41,LONG("D3\\F")));T(CALL(0x3A,LONG("D2\\D4")));T(CALL(0x3A,LONG("D3")));T(CALL(0x3A,LONG("D2")));
 T(mk("R.TXT","r",1,0x20));T(CALL(0x56,LONG("R.TXT"),LONG("r.txt")));T(CALL(0x56,LONG("R.TXT"),LONG("R.TXT")));LS("*.*",0x20);T(CALL(0x41,LONG("R.TXT")));
 /* standard handles */
 h=CALL(0x3C,LONG("OUT"),0x20);T(h);h2=CALL(0x45,1);T(h2);T(CALL(0x46,h,1));
 T(CALL(0x40,1,LONG("write"),LONG(5L)));T(CALL(0x09,LONG("print"))&0);T(CALL(0x02,'c')&0);
 T(CALL(0x46,h2,1));T(CALL(0x3E,h2));T(CALL(0x3E,h));T(sz("OUT"));h=CALL(0x3D,LONG("OUT"),0);for(i=0;i<40;i++)buf[i]=0;CALL(0x3F,h,LONG(buf),LONG(40L));for(i=0;i<5;i++)T(((long*)buf)[i]);CALL(0x3E,h);
 T(CALL(0x41,LONG("OUT")));
 /* date on a handle opened to read */
 T(mk("D.TXT","d",1,0x20));h=CALL(0x3D,LONG("D.TXT"),0);T(CALL(0x57,h,LONG(0x5A3C4A5BL)));T(CALL(0x57,h,LONG(0L))==0x5A3C4A5B);CALL(0x3E,h);
 h=CALL(0x3D,LONG("D.TXT"),1);T(CALL(0x57,h,LONG(0x5A3C4A5BL)));T(CALL(0x57,h,LONG(0L)));T(CALL(0x40,h,LONG("e"),LONG(1L)));T(CALL(0x57,h,LONG(0L))==0x5A3C4A5B);CALL(0x3E,h);
 h=CALL(0x3D,LONG("D.TXT"),0);T(CALL(0x57,h,LONG(0L))==0x5A3C4A5B);CALL(0x3E,h);
 /* modes */
 for(i=0;i<0x120;i+=(i<4?1:i<0x10?12:i<0x50?0x10:0x40)){h=CALL(0x3D,LONG("D.TXT"),i);T(i);T(h);if(h>=0)CALL(0x3E,h);}
 h=CALL(0x3D,LONG("D.TXT"),1);T(CALL(0x3F,h,LONG(buf),LONG(1L)));T(CALL(0x3F,h,LONG(buf),LONG(0L)));CALL(0x3E,h);
 h=CALL(0x3D,LONG("D.TXT"),0);T(CALL(0x40,h,LONG("zz"),LONG(2L)));T(CALL(0x40,h,LONG("zz"),LONG(0L)));CALL(0x3E,h);T(sz("D.TXT"));
 T(CALL(0x41,LONG("D.TXT")));
 /* attributes and searches */
 CALL(0x39,LONG("S"));CALL(0x3B,LONG("S"));
 T(mk("A","",0,0x20));T(mk("B","b",1,0x21));T(mk("C","cc",2,0x22));T(mk("D","ddd",3,0x24));T(mk("E","eeee",4,0));T(CALL(0x39,LONG("F")));T(mk("G","g",1,0x27));
 T(mk("I","i",1,0x40));T(mk("J","j",1,0x80));
 for(i=0;i<0x40;i++){note(0x10000+i);ls("?",i);}
 LS("*.*",0x10);LS("*",0x20);LS("A*",0x20);LS("",0x20);LS("F\\*.*",0x3F);LS("F\\",0x3F);LS("\\AG\\S\\?.*",0x3F);LS("F",0x10);LS(".",0x10);LS("..",0x10);
 T(CALL(0x43,LONG("A"),0xFFFF));T(CALL(0x43,LONG("B"),0xFFFF));T(CALL(0x43,LONG("C"),0xFFFF));T(CALL(0x43,LONG("E"),0xFFFF));T(CALL(0x43,LONG("F"),0xFFFF));T(CALL(0x43,LONG("G"),0xFFFF));
 T(CALL(0x43,LONG("A"),0x00));T(CALL(0x43,LONG("A"),0xFFFF));T(CALL(0x43,LONG("F"),0x12));T(CALL(0x43,LONG("F"),0xFFFF));T(CALL(0x43,LONG("F"),0x10));
 T(CALL(0x56,LONG("C"),LONG("K")));T(CALL(0x43,LONG("K"),0xFFFF));T(CALL(0x56,LONG("B"),LONG("L")));T(CALL(0x43,LONG("L"),0xFFFF));
 T(CALL(0x3C,LONG("L"),0x20));T(CALL(0x3C,LONG("F"),0x20));T(CALL(0x3D,LONG("F"),0));T(CALL(0x41,LONG("L")));T(CALL(0x41,LONG("G")));T(CALL(0x41,LONG("F")));T(CALL(0x41,LONG("K")));T(CALL(0x41,LONG("D")));T(CALL(0x41,LONG("?")));T(CALL(0x3A,LONG("A")));T(CALL(0x39,LONG("A")));T(CALL(0x3B,LONG("A")));
 T(CALL(0x3B,LONG("")));CALL(0x47,0,LONG(buf));T(*(long*)buf);T(CALL(0x3B,LONG("F\\")));CALL(0x47,0,LONG(buf));T(*(long*)buf);T(CALL(0x3B,LONG("\\AG\\S")));T(CALL(0x3B,LONG(".")));T(CALL(0x3B,LONG("..\\S\\F\\..")));CALL(0x47,0,LONG(buf));T(*(long*)buf);
 T(CALL(0x3A,LONG("\\AG\\S")));T(CALL(0x3A,LONG(".")));
 for(i='A';i<='L';i++){char n[2];n[0]=i;n[1]=0;CALL(0x43,LONG(n),0x20);CALL(0x41,LONG(n));}CALL(0x3A,LONG("F"));CALL(0x3B,LONG("\\AG"));T(CALL(0x3A,LONG("S")));
 /* large and odd */
 for(i=0;i<80000;i++)big[i]=(i*7)^(i>>8);
 h=CALL(0x3C,LONG("BIG"),0x20);T(CALL(0x40,h,LONG(big+1),LONG(48001L)));T(CALL(0x42,h,LONG(-40001L),1));for(i=0;i<60000;i++)buf[i]=0xEE;T(CALL(0x3F,h,LONG(buf+3),LONG(70000L)));T(sumof(buf,60000));T(CALL(0x3F,h,LONG(buf),LONG(5L)));
 T(CALL(0x42,h,LONG(30000L),0));T(CALL(0x40,h,LONG(big),LONG(0L)));T(CALL(0x42,h,LONG(0L),2));T(CALL(0x42,h,LONG(1L),2));T(CALL(0x42,h,LONG(-1L),0));T(CALL(0x42,h,LONG(0L),3));T(CALL(0x40,h,LONG(big+5),LONG(333L)));CALL(0x3E,h);T(sz("BIG"));
 /* two opens of a file */
 h=CALL(0x3D,LONG("BIG"),2);h2=CALL(0x3D,LONG("BIG"),2);T(h);T(h2);if(h2>=0){T(CALL(0x42,h2,LONG(100L),0));T(CALL(0x40,h,LONG("QQ"),LONG(2L)));T(CALL(0x42,h2,LONG(0L),0));T(CALL(0x3F,h2,LONG(buf),LONG(2L)));T(buf[0]);T(CALL(0x3E,h2));}T(CALL(0x3E,h));
 h=CALL(0x3D,LONG("BIG"),0);h2=CALL(0x3D,LONG("BIG"),0);T(h);T(h2);h3=CALL(0x3C,LONG("BIG"),0x20);T(h3);if(h3>=0)CALL(0x3E,h3);T(CALL(0x56,LONG("BIG"),LONG("BIH")));CALL(0x3E,h2);CALL(0x3E,h);
 CALL(0x41,LONG("BIG"));CALL(0x41,LONG("BIH"));
 finish();}
