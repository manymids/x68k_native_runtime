import os,struct,sys,json
FE=os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','..','tests','fe'))
HERE=os.path.dirname(os.path.abspath(__file__))
I=[0,1,0xFFFFFFFF,2,7,100,0xFFFFFF9C,0x10000,0xFFFF,0x7FFFFFFF,0x80000000,0x80000001,12345]
F=[0,0x80000000,0x3F800000,0xBF800000,0x3FC00000,0x40000000,0x40400000,0x3DCCCCCD,0x7F7FFFFF,0x00800000,0x00000001,0x80000001,0x007FFFFF,0x7F800000,0xFF800000,0x7FC00000,0x7F800001,0xFFC00000,0x501502F9,0xC0200000,0x4F000000,0xCF000000,0xCF000001,0x4EFFFFFF,0x3F000000]
def d(x): return struct.unpack('>Q',struct.pack('>d',x))[0]
D=[0,1<<63,d(1),d(-1),d(1.5),d(2),d(3),d(.1),0x7FEFFFFFFFFFFFFF,0x0010000000000000,1,(1<<63)|1,0x000FFFFFFFFFFFFF,0x7FF0000000000000,0xFFF0000000000000,0x7FF8000000000000,0x7FF0000000000001,0xFFF8000000000000,d(1e10),d(-2.5),d(2147483647.0),d(2147483648.0),d(-2147483648.0),d(-2147483649.0),d(1e39),d(1e-40),d(1e-46),d(16777217.0)]
I2=[0xFE00,0xFE01,0xFE02,0xFE04,0xFE05,0xFE06,0xFE08,0xFE09]; I1=[0xFE1A,0xFE1C]; F2=[0xFE59,0xFE5B,0xFE5C,0xFE5D,0xFE5E]; F1=[0xFE1D,0xFE1E]; D2=[0xFE29,0xFE2B,0xFE2C,0xFE2D,0xFE2E]; D1=[0xFE1B,0xFE1F]
J=0x5A5A1234
I1v=I+[16777217,0x7FFFFF80,0x80000040]
def cases():
    for op in I2:
        for a in I:
            for b in I: yield op,a,b,J,J
    for op in I1:
        for a in I1v: yield op,a,J,J,J
    for op in F2:
        for a in F:
            for b in F: yield op,a,b,J,J
    for op in F1:
        for a in F: yield op,a,J,J,J
    for op in D2:
        for a in D:
            for b in D: yield op,a>>32,a&0xFFFFFFFF,b>>32,b&0xFFFFFFFF
    for op in D1:
        for a in D: yield op,a>>32,a&0xFFFFFFFF,J,J
cs=list(cases())
if __name__=='__main__':
    open(os.path.join(FE,'cases.txt'),'w').write(''.join('%04X %08X %08X %08X %08X\n'%c for c in cs))
    arr=lambda n,v:'static const unsigned long %s[]={%s};\n'%(n,','.join('0x%XUL'%x for x in v))
    s='#include <x68k/dos.h>\n'+arr('I',I)+arr('I1v',I1v)+arr('F',F)+arr('D',[y for x in D for y in (x>>32,x&0xFFFFFFFF)])
    s+='static unsigned long r[5*%d+8]; static unsigned long *p=r;\n'%(len(cs))
    for op in I2+I1+F2+F1+D2+D1:
        s+='''static void f%X(unsigned long a,unsigned long b,unsigned long c,unsigned long d){unsigned long in[4];in[0]=a;in[1]=b;in[2]=c;in[3]=d;
 __asm__ volatile("move.l %%0,%%%%a0\\n\\tmove.l %%1,%%%%a1\\n\\tmovem.l (%%%%a0),%%%%d0-%%%%d3\\n\\tmovem.l %%%%a1,-(%%%%sp)\\n\\t.short 0x023c\\n\\t.short 0\\n\\t.short 0x%X\\n\\tmove.w %%%%sr,-(%%%%sp)\\n\\tmove.l 2(%%%%sp),%%%%a1\\n\\tmovem.l %%%%d0-%%%%d3,(%%%%a1)\\n\\tmoveq #0,%%%%d0\\n\\tmove.w (%%%%sp)+,%%%%d0\\n\\tmove.l %%%%d0,16(%%%%a1)\\n\\taddq.l #4,%%%%sp"::"g"(in),"g"(p):"d0","d1","d2","d3","a0","a1","cc","memory");p+=5;}\n'''%(op,op)
    J_='0x5A5A1234UL'
    b=''
    n=len
    for op in I2: b+='for(i=0;i<%d;i++)for(j=0;j<%d;j++)f%X(I[i],I[j],%s,%s);\n'%(n(I),n(I),op,J_,J_)
    for op in I1: b+='for(i=0;i<%d;i++)f%X(I1v[i],%s,%s,%s);\n'%(n(I1v),op,J_,J_,J_)
    for op in F2: b+='for(i=0;i<%d;i++)for(j=0;j<%d;j++)f%X(F[i],F[j],%s,%s);\n'%(n(F),n(F),op,J_,J_)
    for op in F1: b+='for(i=0;i<%d;i++)f%X(F[i],%s,%s,%s);\n'%(n(F),op,J_,J_,J_)
    for op in D2: b+='for(i=0;i<%d;i++)for(j=0;j<%d;j++)f%X(D[2*i],D[2*i+1],D[2*j],D[2*j+1]);\n'%(n(D),n(D),op)
    for op in D1: b+='for(i=0;i<%d;i++)f%X(D[2*i],D[2*i+1],%s,%s);\n'%(n(D),op,J_,J_)
    s+='int main(void){int i,j;\n'+b+'''{static char m[]="ADDR 00000000\\r\\n";unsigned long a=(unsigned long)r;for(i=0;i<8;i++){int k=(a>>(28-4*i))&15;m[5+i]=k<10?'0'+k:'A'+k-10;}_dos_print(m);}
 _dos_print("FEDONE\\r\\n");_dos_getchar();return 0;}\n'''
    open(os.path.join(HERE,'fex.c'),'w').write(s); print(len(cs))
