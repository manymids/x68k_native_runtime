#include "common.h"

static void address(long p) {
    note(p < 0 ? p : p - (long)me);
}
static void owner(long p) {
    if (p < 0) { note(p); return; }
    unsigned long v=W32(p-12);
    note(v==me ? 1 : v==me+16 ? 2 : v==0 ? 0 : 3);
}
static void look(const char *line, const char *text) {
    static char name[100], args[100], env[120];
    int i;
    for (i=0;i<100;i++) name[i]=args[i]=0;
    for (i=0;i<120;i++) env[i]=0;
    *(unsigned long*)env=120;
    for (i=0;line[i];i++) env[4+i]=line[i];
    for (i=0;text[i];i++) name[i]=text[i];
    exec(2,name,args,env);
    note(regs[0]);
    note((unsigned char)args[0]);
    note((unsigned char)args[1]);
    /* Normalize drive letter, but keep the full spelling in the hash. */
    unsigned long result=0;
    for(i=0;name[i];i++) {
        unsigned char c=name[i];
        if(i==0&&name[1]==':') c='@';
        result=result*33+c;
    }
    note(result);
}
int main(void) {
    long a,b,c,d,e,f,g,h;
    int i;
    me=dos(0x51,0,0)-16;
    a=CALL(0x48,LONG(0x51)); b=CALL(0x48,LONG(0x411));
    c=CALL(0x48,LONG(0x31)); d=CALL(0x48,LONG(0x231));
    e=CALL(0x48,LONG(0x21));
    address(a); address(b); address(c); address(d); address(e);
    note(CALL(0x49,LONG(b))); note(CALL(0x49,LONG(d)));
    f=CALL(0x58,1,LONG(0x110)); address(f);
    g=CALL(0x58,0,LONG(0x110)); address(g);
    h=CALL(0x58,0x8000,LONG(0x40),LONG(me)); address(h); owner(h);
    long j=CALL(0x58,0x8000,LONG(0x40),LONG(me+16)); address(j); owner(j);
    long k=CALL(0x58,0x8101,LONG(0x40),LONG(me)); address(k); owner(k);
    if(h>=0) note(CALL(0x49,LONG(h))); else note(h);
    if(j>=0) note(CALL(0x49,LONG(j))); else note(j);
    if(k>=0) note(CALL(0x49,LONG(k))); else note(k);
    note(CALL(0x49,LONG(0)));
    CALL(0x0e,2);
    note(CALL(0x39,LONG("\\XR42")));
    note(CALL(0x3b,LONG("\\XR42")));
    put("CHILD.X",child_x,child_end-child_x);
    note(CALL(0x39,LONG("SUB")));
    for(i=0;i<3;i++) {
        exec(0,"CHILD.X","\001K",0);
        note(regs[0]);
        unsigned long t=W32(0x1caa);
        note(t-me);
        note(W32(t+8)-t);
        note(W32(t+4)>>24);
    }
    exec(0,"CHILD.X","\001G",0);
    note(regs[0]); note(dos(0x51,0,0)-16==me);
    note(CALL(0x3b,LONG("SUB")));
    look("PATH=\\XR42","CHILD xy");
    look("Path=\\XR42","CHILD xy");
    look("path=\\XR42","CHILD xy");
    look("path=;\\NONE;;\\XR42;","CHILD xy");
    look("path=\\XR42\\","CHILD xy");
    look("path= \\XR42","CHILD xy");
    look("path=\\XR42","child\txy");
    look("path=\\XR42","CHILD.X xy");
    W32(0xfe4)=(unsigned long)table;
    W32(0xfe8)=(unsigned long)next-(unsigned long)table;
    W32(0xfe0)=0x57343250; /* W42P */
    for(;;) {}
}
