import os,struct,collections
FE=os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','..','tests','fe'))
cs=[tuple(int(x,16) for x in l.split()) for l in open(os.path.join(FE,'cases.txt'))]
b=open(os.path.join(FE,'m0.bin'),'rb').read(); m0=[struct.unpack('>5I',b[i*20:i*20+20]) for i in range(len(cs))]
_m3=os.path.join(FE,'m3.txt')
m3=[tuple(int(x,16) for x in l.split()) if 'N' not in l else None for l in open(_m3)] if os.path.exists(_m3) else [None]*len(cs)
N={0xFE00:'LMUL',0xFE01:'LDIV',0xFE02:'LMOD',0xFE04:'UMUL',0xFE05:'UDIV',0xFE06:'UMOD',0xFE08:'IMUL',0xFE09:'IDIV',0xFE1A:'LTOD',0xFE1B:'DTOL',0xFE1C:'LTOF',0xFE1D:'FTOL',0xFE1E:'FTOD',0xFE1F:'DTOF',0xFE29:'DCMP',0xFE2B:'DADD',0xFE2C:'DSUB',0xFE2D:'DMUL',0xFE2E:'DDIV',0xFE59:'FCMP',0xFE5B:'FADD',0xFE5C:'FSUB',0xFE5D:'FMUL',0xFE5E:'FDIV'}
tot=collections.Counter();val=collections.Counter();cc=collections.Counter();ex=collections.defaultdict(list)
def sp(c):
    op,a,bb,c2,d=c
    def s32(x): e=(x>>23)&255; return e==255 or e==0
    def s64(x): e=(x>>20)&2047; return e==2047 or e==0
    if op in(0xFE59,0xFE5B,0xFE5C,0xFE5D,0xFE5E): return s32(a) or s32(bb)
    if op in(0xFE1D,0xFE1E): return s32(a)
    if op in(0xFE29,0xFE2B,0xFE2C,0xFE2D,0xFE2E): return s64(a) or s64(c2)
    if op in(0xFE1B,0xFE1F): return s64(a)
    return False
norm=collections.Counter();normbad=collections.Counter()
for c,x,y in zip(cs,m0,m3):
    o=c[0];tot[o]+=1
    if not sp(c): norm[o]+=1
    if y is None:
        continue
    if x!=y:
        ex[o].append((c,x,y))
        if x[:4]!=y[:4]: val[o]+=1
        else: cc[o]+=1
        if not sp(c): normbad[o]+=1
print('op total bad_value bad_ccr_only | ordinary-input bad/total')
for o in tot: print(N[o],tot[o],val[o],cc[o],'|',normbad[o],'/',norm[o])
print(sum(tot.values()),sum(val.values()),sum(cc.values()),sum(normbad.values()),sum(norm.values()))
h=lambda t:' '.join('%X'%v for v in t)
for o in ex:
    print('==',N[o]); l=[e for e in ex[o] if not sp(e[0])][:5]+[e for e in ex[o] if sp(e[0])][:4]
    for c,x,y in l: print('  in',h(c[1:]),'| M0',h(x),'| M3',h(y))
