/* Independent W4.1 probe. Only the DOS ABI and marker protocol are shared. */
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned long u32;
typedef long i32;
#define W8(a) (*(volatile u8 *)(a))
#define W32(a) (*(volatile u32 *)(a))
#define ASM0(op,name) static i32 name(void) { i32 r; __asm__ volatile(".short " #op "\n\tmove.l %%d0,%0":"=d"(r)::"d0","d1","d2","a0","a1","a2","cc","memory"); return r; }
#define ASM_W(op,name) static i32 name(u16 a) { i32 r; __asm__ volatile("move.w %1,-(%%sp)\n\t.short " #op "\n\taddq.l #2,%%sp\n\tmove.l %%d0,%0":"=d"(r):"d"(a):"d0","d1","d2","a0","a1","a2","cc","memory"); return r; }
#define ASM_P(op,name) static i32 name(const void *a) { i32 r; __asm__ volatile("move.l %1,-(%%sp)\n\t.short " #op "\n\taddq.l #4,%%sp\n\tmove.l %%d0,%0":"=d"(r):"a"(a):"d0","d1","d2","a0","a1","a2","cc","memory"); return r; }
#define ASM_PW(op,name) static i32 name(const void *a,u16 b) { i32 r; __asm__ volatile("move.w %2,-(%%sp)\n\tmove.l %1,-(%%sp)\n\t.short " #op "\n\taddq.l #6,%%sp\n\tmove.l %%d0,%0":"=d"(r):"a"(a),"d"(b):"d0","d1","d2","a0","a1","a2","cc","memory"); return r; }
#define ASM_WPL(op,name) static i32 name(u16 a,void *b,u32 c) { i32 r; __asm__ volatile("move.l %3,-(%%sp)\n\tmove.l %2,-(%%sp)\n\tmove.w %1,-(%%sp)\n\t.short " #op "\n\tlea 10(%%sp),%%sp\n\tmove.l %%d0,%0":"=d"(r):"d"(a),"a"(b),"d"(c):"d0","d1","d2","a0","a1","a2","cc","memory"); return r; }
ASM0(0xff19,curdrv)
ASM_W(0xff0e,chgdrv)
ASM_W(0xff3e,close_file)
ASM_W(0xff45,dup_file)
ASM_P(0xff39,mkdir)
ASM_P(0xff3b,chdir)
ASM_P(0xff4f,next_file)
ASM_PW(0xff3c,create)
ASM_PW(0xff3d,open_file)
ASM_PW(0xff43,chmod)
ASM_WPL(0xff40,write_file)
ASM_WPL(0xff3f,read_file)

static i32 seek(u16 h, i32 at, u16 mode) {
    i32 r;
    __asm__ volatile("move.w %3,-(%%sp)\n\tmove.l %2,-(%%sp)\n\tmove.w %1,-(%%sp)\n\t.short 0xff42\n\taddq.l #8,%%sp\n\tmove.l %%d0,%0":"=d"(r):"d"(h),"d"(at),"d"(mode):"d0","d1","d2","a0","a1","a2","cc","memory");
    return r;
}
static i32 curdir(u16 drive, void *out) {
    i32 r;
    __asm__ volatile("move.l %2,-(%%sp)\n\tmove.w %1,-(%%sp)\n\t.short 0xff47\n\taddq.l #6,%%sp\n\tmove.l %%d0,%0":"=d"(r):"d"(drive),"a"(out):"d0","d1","d2","a0","a1","a2","cc","memory");
    return r;
}
static i32 first_file(void *out,const void *pat,u16 attr) {
    i32 r;
    __asm__ volatile("move.w %3,-(%%sp)\n\tmove.l %2,-(%%sp)\n\tmove.l %1,-(%%sp)\n\t.short 0xff4e\n\tlea 10(%%sp),%%sp\n\tmove.l %%d0,%0":"=d"(r):"a"(out),"a"(pat),"d"(attr):"d0","d1","d2","a0","a1","a2","cc","memory");
    return r;
}
static u32 records[256]; static u16 used;
static u8 buffer[160], search_buffer[60], data[]="abcdef";
static void note(i32 v) {records[used++]=(u32)v;}
static void touch(const char *name) {
    i32 h=create(name,0x20); note(h);
    if(h>=0) note(close_file(h)); else note(-999);
}
static i32 length(const u8 *p) {i32 n=0; while(*p++ && n<150) n++;return n;}
static void search(const char *pat, u16 flags) {
    i32 d=first_file(search_buffer,pat,flags), start=d, count=0;
    u32 sums=0;
    while(d>=0 && count<40) {
        const u8 *p=search_buffer+30;
        u32 h=0;
        while(*p) h=h*33+*p++;
        sums+=h; count++; d=next_file(search_buffer);
    }
    note(start); note(count); note(d); note(sums);
}
static char directory[]="ABCDEFGHIJKLMNOPQR"; /* 18 bytes, path limit reached at 4 levels */
static const char a[]="\x83\x41.M4"; /* These two valid Shift_JIS codes share an ASCII-folded trail. */
static const char b[]="\x83\x61.M4";
int main(void) {
    i32 h,d,handles[40],count,i,r;
    int m3 = (W32(0xbc) == 0x1000);
    chgdrv(2);
    note(mkdir("\\RVT")); note(chdir("\\RVT"));
    touch("12345678901234567.TXT");
    touch("123456789012345678.ABC");
    touch("1234567890123456789.TXT");
    touch("ABCDE.ABCD");
    touch("\x8a\xbf\x8e\x9a\x8a\xbf\x8e\x9a\x8a\xbf\x8e\x9a\x8a\xbf\x8e\x9a\x8a\xbf.TXT");
    touch("\x8a\xbf\x8e\x9a\x8a\xbf\x8e\x9a\x8a\xbf\x8e\x9a\x8a\xbf\x8e\x9a\x8a\xbf\x8e\x9a.TXT");
    touch("A1Z.TXT"); touch("A12.TXT"); touch("AZ.TXT"); touch("B1Z.TXT");
    touch("A.X"); touch("AB"); touch("ABC.TXT");
    touch(a); touch(b);
    note(chmod(a,0x22)); note(chmod(a,0xffff)); note(chmod(b,0xffff));
    search(a,0x3f); search(b,0x3f); search("?.M4",0x3f); search("??.M4",0x3f);
    search("A*Z.TXT",0x3f); search("A?Z.TXT",0x3f); search("A*.?",0x3f);
    search("A*.*",0x3f); search("A*",0x3f); search("*",0x3f);
    /* Shared position and close the original before reading the duplicate. */
    h=create("HOLD.BIN",0x20); note(h); note(write_file(h,data,6)); note(seek(h,2,0));
    d=dup_file(h); note(d); note(close_file(h));
    note(read_file(d,buffer,2)); note((buffer[0]<<8)|buffer[1]); note(seek(d,0,1));
    note(close_file(d));
    /* Keep duplicating until the resource limit; a failed CREATE must not create/truncate. */
    h=open_file("HOLD.BIN",0); note(h); handles[0]=h; count=1;
    for(i=1;i<40;i++) {
        r=dup_file(h);
        if(r<0) break;
        handles[count++]=r;
    }
    note(count); note(r);
    note(create("OVER.TXT",0x20));
    note(create("HOLD.BIN",0x20));
    note(close_file(handles[--count]));
    r=open_file("OVER.TXT",0); note(r); if(r>=0) close_file(r);
    for(i=0;i<count;i++) close_file(handles[i]);
    h=open_file("HOLD.BIN",0); note(h); note(seek(h,0,2)); note(close_file(h));
    /* A zero length WRITE at an offset and EOF. */
    h=create("ZEROW.BIN",0x20); note(write_file(h,data,6)); note(seek(h,3,0));
    note(write_file(h,data,0)); note(seek(h,0,2)); note(close_file(h));
    /* Current path longer than 64 bytes, with an isolated canary only in M3. */
    chdir("\\");
    if(m3) W8(0x0d42)=0x7b;
    for(i=0;i<5;i++) {
        note(mkdir(directory)); note(chdir(directory)); note(curdir(0,buffer));
        note(length(buffer));
    }
    note(m3?W8(0x0d42):0x7b);
    chdir("\\");
    if(m3) {
        /* M3's documented guest work, independent of the _CHDIR API. */
        W8(0x0d00)='R'; W8(0x0d01)='V'; W8(0x0d02)='T'; W8(0x0d03)=0;
        note(curdir(0,buffer)); note(length(buffer));
        h=open_file("HOLD.BIN",0); note(h); if(h>=0) close_file(h);
    } else {
        note(chdir("\\RVT")); note(curdir(0,buffer)==0?length(buffer):-1);
        h=open_file("HOLD.BIN",0); note(h); if(h>=0) close_file(h);
    }
    W32(0xfe4)=(u32)records; W32(0xfe8)=used*4; W32(0xfe0)=0x57463431; /* WF41 */
    for(;;) {}
}

