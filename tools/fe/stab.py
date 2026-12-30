import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)),'cmp.py'),encoding='utf-8').read().split("print('op total")[0])
L=lambda f:[struct.unpack('>5I',open(os.path.join(FE,f),'rb').read()[i*20:i*20+20]) for i in range(len(cs))]
A,B,C=L('var_a.bin'),L('var_0x0.bin'),L('var_0xFFFFFFFF.bin')
un={0xFE1A,0xFE1C,0xFE1D,0xFE1E,0xFE1B,0xFE1F}
uns=collections.Counter();sv=collections.Counter();scc=collections.Counter()
for c,a,b,d,y in zip(cs,A,B,C,m3):
    o=c[0]
    k=lambda r:(r[0],r[4]) if o in un else (r[0],r[1],r[4])
    if not(k(a)==k(b)==k(d)): uns[o]+=1; continue
    if y is None: continue
    if a[:2]!=y[:2]: sv[o]+=1
    elif a[4]!=y[4]: scc[o]+=1
print('op total unstable stable_value_bad stable_ccr_bad')
for o in tot: print(N[o],tot[o],uns[o],sv[o],scc[o])
print(sum(tot.values()),sum(uns.values()),sum(sv.values()),sum(scc.values()))
