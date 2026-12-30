import os,sys
FE=os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','..','tests','fe2'))
HERE=os.path.dirname(os.path.abspath(__file__))
NPER=2400
I2=[0xFE00,0xFE01,0xFE02,0xFE04,0xFE05,0xFE06,0xFE08,0xFE09]; F2=[0xFE59,0xFE5B,0xFE5C,0xFE5D,0xFE5E]; I1=[0xFE1A,0xFE1C]; F1=[0xFE1D,0xFE1E]; D1=[0xFE1B,0xFE1F]; DC=[0xFE29]
OPS=[(o,0) for o in I2+I1]+[(o,1) for o in F2+F1]+[(o,2) for o in D1+DC]
SI=[0,1,0xFFFFFFFF,0x7FFFFFFF,0x80000000,0x8000,0x7FFF,0xFFFF8000,0x10000,10,0xFFFE,0x80000001,0xFFFFFF00,0x55555555,3,0x40000000]
SF=[0,0x80000000,0x7F800000,0xFF800000,0x7FC00001,0x7F800002,0xFFFFFFFF,1,0x80000001,0x007FFFFF,0x807FFFFF,0x00800000,0x80800000,0x00800001,0x7F7FFFFF,0xFF7FFFFF,0x3F800000,0x3F800001,0x3F7FFFFF,0x4B000000,0x4B7FFFFF,0x4EFFFFFF,0x4F000000,0xCF000000]
st=0x2F6E2B1
def nx():
    global st
    st^=(st<<13)&0xFFFFFFFF; st^=st>>17; st^=(st<<5)&0xFFFFFFFF; return st
def gi():
    m=nx()&3; v=nx()
    return v if m==0 else ((v&0x1FF)-256)&0xFFFFFFFF if m==1 else SI[(v>>8)%len(SI)] if m==2 else v>>(nx()&31)
def gf():
    m=nx()&3; v=nx()
    if m==0: return v
    if m==1: return SF[(v>>8)%len(SF)]
    return (v&0x807FFFFF)|((115+nx()%30 if m==2 else nx()%255)<<23)
def gd():
    m=nx()&3; v=nx(); w=nx()
    if m==0: return v,w
    if m==1: return SF[(v>>8)%len(SF)] and [0x7FF00000,0xFFF00000,0x7FF80000,0,0x80000000,0x00100000,0x7FEFFFFF,0x3FF00000][(v>>8)&7], (0 if w&1 else 0xFFFFFFFF if w&2 else 1)
    return (v&0x800FFFFF)|((1000+nx()%64 if m==2 else 870+nx()%320)<<20), (w if w&3 else 0)
SPEC=[(0,0),(0x80000000,0),(0,1),(0x80000000,1),(0x000FFFFF,0xFFFFFFFF),(0x800FFFFF,0xFFFFFFFF),
      (0x00100000,0),(0x80100000,0),(0x7FEFFFFF,0xFFFFFFFF),(0xFFEFFFFF,0xFFFFFFFF),
      (0x7FF00000,0),(0xFFF00000,0),(0x7FF80000,0),(0xFFF80000,0),(0x7FF00000,1),(0xFFF00000,1),
      (0x3FF00000,0),(0xBFF00000,0)]
MANTS=(0,1,0xFFFFFFFFFFFFF,0x8000000000001,0xFFF,0x7FFFFFFFFFFFF)
def pack(sign,exp,mant):
    mant&=(1<<52)-1; exp&=0x7FF
    return ((sign&1)<<31)|((exp&0x7FF)<<20)|(mant>>32), mant&0xFFFFFFFF
def structured(kind):
    """2400 doubles: specials, exponent gaps 0..60, cancellation, low bits, round edges, overflow, underflow."""
    out=[]
    for a in SPEC:
        for b in SPEC:
            out.append((a[0],a[1],b[0],b[1]))
    k=0
    while len(out)<NPER:
        diff=k%61
        exp=8+(k*17)%2000
        if exp+diff>0x7FE: exp=0x7FE-diff
        sa=(k>>6)&1; sb=(k>>7)&1
        if kind in ('add','sub') and k%5==0: sb=1-sa
        ma=MANTS[k%6]|1; mb=MANTS[(k//6)%6]|5
        ma=(ma^(k*0x9E3779B97))&0xFFFFFFFFFFFFF|1
        mb=(mb^(k*0xBF58476D1))&0xFFFFFFFFFFFFF|5
        ea,eb=exp,exp+diff
        if kind=='mul':
            band=k%4
            if band==0: ea,eb=0x700+(k%0x80),0x700+((k*3)%0x80)
            elif band==1: ea,eb=8+(k%40),8+((k*5)%40)
            elif band==2: ea,eb=0x300+(k%0x100),0x280+((k*7)%0x100)
        elif kind=='div':
            band=k%4
            if band==0: ea,eb=0x700+(k%0x40),0x8+(k%30)
            elif band==1: ea,eb=0x8+(k%20),0x700+(k%0x40)
            elif band==2: ea,eb=0x400,max(1,0x400-(k%61))
            else: ea,eb=exp,max(1,exp-diff)
        a=pack(sa,ea,ma); b=pack(sb,eb,mb)
        out.append((a[0],a[1],b[0],b[1])); k+=1
    return out[:NPER]
def darith():
    for o,kind in ((0xFE2B,'add'),(0xFE2C,'sub'),(0xFE2D,'mul'),(0xFE2E,'div')):
        for a,b,c,d in structured(kind):
            yield o,a,b,c,d
def cases():
    global st; st=0x2F6E2B1
    for o,t in OPS:
        for k in range(NPER):
            if t==0: a=gi();b=gi();c=nx();d=nx()
            elif t==1: a=gf();b=gf();c=nx();d=nx()
            else:
                a,b=gd();c,d=gd()
                if nx()&7==0: c,d=a,b
            yield o,a,b,c,d
    yield from darith()
cs=list(cases())
if __name__=='__main__':
    open(os.path.join(FE,'cases.txt'),'w').write(''.join('%04X %08X %08X %08X %08X\n'%c for c in cs))
    arr=lambda n,v:'static const unsigned long %s[]={%s};\n'%(n,','.join('0x%XUL'%x for x in v))
    s='#include <x68k/dos.h>\n'+arr('SI',SI)+arr('SF',SF)+arr('SD',[0x7FF00000,0xFFF00000,0x7FF80000,0,0x80000000,0x00100000,0x7FEFFFFF,0x3FF00000])
    s+='static unsigned long r[5UL*%dUL+8]; static unsigned long *p=r; static unsigned long st=0x2F6E2B1UL;\n'%len(cs)
    s+='''static unsigned long nx(void){st^=st<<13;st^=st>>17;st^=st<<5;return st;}
static unsigned long umod(unsigned long v,unsigned long n){unsigned long r=0;int i;for(i=31;i>=0;i--){r=(r<<1)|((v>>i)&1);if(r>=n)r-=n;}return r;}
static unsigned long gi(void){unsigned long m=nx()&3,v=nx();if(m==0)return v;if(m==1)return (v&0x1FF)-256;if(m==2)return SI[umod(v>>8,16)];m=nx()&31;return v>>m;}
static unsigned long gf(void){unsigned long m=nx()&3,v=nx(),e;if(m==0)return v;if(m==1)return SF[umod(v>>8,24)];e=m==2?115+umod(nx(),30):umod(nx(),255);return (v&0x807FFFFFUL)|(e<<23);}
static unsigned long dl;
static unsigned long gd(void){unsigned long m=nx()&3,v=nx(),w=nx(),e;if(m==0){dl=w;return v;}if(m==1){dl=(w&1)?0:(w&2)?0xFFFFFFFFUL:1;return SF[umod(v>>8,24)]?SD[(v>>8)&7]:0;}e=m==2?1000+umod(nx(),64):870+umod(nx(),320);dl=(w&3)?w:0;return (v&0x800FFFFFUL)|(e<<20);}
'''
    for o,t in OPS+[(o,2) for o in (0xFE2B,0xFE2C,0xFE2D,0xFE2E)]:
        s+='''static void f%X(unsigned long a,unsigned long b,unsigned long c,unsigned long d){unsigned long in[4];in[0]=a;in[1]=b;in[2]=c;in[3]=d;
 __asm__ volatile("move.l %%0,%%%%a0\\n\\tmove.l %%1,%%%%a1\\n\\tmovem.l (%%%%a0),%%%%d0-%%%%d3\\n\\tmovem.l %%%%a1,-(%%%%sp)\\n\\t.short 0x023c\\n\\t.short 0\\n\\t.short 0x%X\\n\\tmove.w %%%%sr,-(%%%%sp)\\n\\tmove.l 2(%%%%sp),%%%%a1\\n\\tmovem.l %%%%d0-%%%%d3,(%%%%a1)\\n\\tmoveq #0,%%%%d0\\n\\tmove.w (%%%%sp)+,%%%%d0\\n\\tmove.l %%%%d0,16(%%%%a1)\\n\\taddq.l #4,%%%%sp"::"g"(in),"g"(p):"d0","d1","d2","d3","a0","a1","cc","memory");p+=5;}\n'''%(o,o)
    dub=list(darith())
    s+='static const unsigned long DD[]={%s};\n'%(','.join('0x%XUL'%x for row in dub for x in row[1:]))
    s+='int main(void){int i,k;unsigned long a,b,c,d;unsigned n;\n'
    for o,t in OPS:
        g={0:'a=gi();b=gi();c=nx();d=nx();',1:'a=gf();b=gf();c=nx();d=nx();',2:'a=gd();b=dl;c=gd();d=dl;if((nx()&7)==0){c=a;d=b;}'}[t]
        s+='for(k=0;k<%d;k++){%sf%X(a,b,c,d);}\n'%(NPER,g,o)
    for i,o in enumerate((0xFE2B,0xFE2C,0xFE2D,0xFE2E)):
        s+='for(n=%d;n<%d;n++){const unsigned long *q=DD+n*4;f%X(q[0],q[1],q[2],q[3]);}\n'%(i*NPER,(i+1)*NPER,o)
    s+='''{static char m[]="ADDR 00000000 00000000\\r\\n";unsigned long a=(unsigned long)r;for(i=0;i<8;i++){int k=(a>>(28-4*i))&15;m[5+i]=k<10?'0'+k:'A'+k-10;k=(st>>(28-4*i))&15;m[14+i]=k<10?'0'+k:'A'+k-10;}_dos_print(m);}
 _dos_getchar();return 0;}\n'''
    open(os.path.join(HERE,'fex_extra.c'),'w').write(s); print(len(cs),'end state %08X'%st)
