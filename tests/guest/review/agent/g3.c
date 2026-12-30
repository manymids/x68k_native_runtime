#define MARKER 0x41475233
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
int main(void){int i;static unsigned char env[40]={0,0,0,40,'p','a','t','h','=','B',0,0};long r;unsigned short four[3];
 W32(0xfe4)=(unsigned long)table;W32(0xfe8)=8000;me=dos(0x51,0,0)-16;CALL(0x0E,2);CALL(0x39,LONG("\\AH"));CALL(0x3B,LONG("\\AH"));
 put("KID.X",child_x,child_end-child_x);put("DATA","0123456789abcdef",16);CALL(0x39,LONG("DIR.X"));put("TEXT","x",1);put("NAME.TXT","x",1);
 usual=chain();T(CALL(0x3D,LONG("DATA"),0));
 P("r");S();P("orp");S();P("dr");S();P("dcr");S();CALL(0x3E,5);T(CALL(0x3D,LONG("DATA"),0));S();
 P("cor");S();T(CALL(0x3D,LONG("DATA"),0));S();P("w2");S();for(i=5;i<21;i++)CALL(0x3E,i);T(CALL(0x3D,LONG("DATA"),0));S();
 P("grgrgrx");S();P("ogogogoy");S();P("gq");S();P("q");S();P("aAaq");S();T(CALL(0x49,LONG(0L)));S();
 P("gaAq");S();T(CALL(0x49,LONG(0L)));S();
 /* command lines */
 P("l");{int j;for(i=0;i<255;i++)cl[i+1]='.';cl[1]='l';cl[0]=255;cl[256]='!';T(ex(0,"KID.X",cl,0));for(j=1;j<=mb[0];j++)note(mb[j]);cl[0]=3;cl[1]='l';cl[2]=0;cl[3]='l';T(ex(0,"KID.X",cl,0));for(j=1;j<=mb[0];j++)note(mb[j]);
 cl[0]=2;cl[1]='e';cl[2]='q';T(ex(0,"KID.X",cl,env));for(j=1;j<=mb[0];j++)note(mb[j]);cl[0]=3;cl[1]='g';cl[2]='e';cl[3]='q';T(ex(0,"KID.X",cl,env));for(j=1;j<=mb[0];j++)note(mb[j]);}
 S();
 /* names */
 cl[0]=1;cl[1]='q';
 T(ex(0,"kid.x",cl,0));T(ex(0,"KID.X ",cl,0));T(ex(0," KID.X",cl,0));T(ex(0,"KID",cl,0));T(ex(0,"KID.",cl,0));T(ex(0,"",cl,0));T(ex(0,"DIR.X",cl,0));T(ex(0,"DIR.X\\KID.X",cl,0));T(ex(0,"K*.X",cl,0));T(ex(0,"NOPE\\KID.X",cl,0));T(ex(0,"..\\AH\\KID.X",cl,0));T(ex(0,"TEXT",cl,0));T(ex(0,"NAME.TXT",cl,0));T(ex(0,"NONE.TXT",cl,0));T(ex(0,"NONE.X",cl,0));T(ex(0,"/AH/KID.X",cl,0));T(ex(0,"Q:KID.X",cl,0));T(ex(0,".\\KID.X",cl,0));S();
 T2("KID a b");T2("KID");T2("KID  a");T2("KID\ta");T2("KID a ");T2(" KID a");T2("kid/a");T2("KID.X/a");T2("KID-a");T2("KID.X a");T2("KID.");T2("DIR");T2("DIR.X");T2("DATA");T2("TEXT");T2("NAME.TXT q");T2("\"KID\" a");T2("");T2(" ");T2("NONE");T2("K?D");T2("KID.R");T2("\\AH\\KID");T2(".\\KID");T2("..\\AH\\KID");T2("KID;a");T2("KID<a");T2("KID>a");T2("KID,a");T2("KID=a");
 for(i=0;i<290;i++)ln[i]=0;{static char lg[290];lg[0]='K';lg[1]='I';lg[2]='D';lg[3]=' ';for(i=4;i<250;i++)lg[i]='a'+i%26;T(ex(2,lg,ln,0));note(ln[0]);note(ln[246]);note(ln[247]);}
 /* loads only, two deep, then exits */
 T(full(ex(1,"KID.X","\001q",0))>0);r=regs[0];T(chain()-usual);T((unsigned long)r-dos(0x51,0,0));
 four[0]=4;four[1]=r>>16;four[2]=r;exec_call(four,6);T(regs[0]);T(chain()-usual);T(dos(0x51,0,0)-16==me);
 {unsigned long q=dos(0x51,0,0)-16;T(((unsigned long*)q)[1]==me);}
 finish();}
