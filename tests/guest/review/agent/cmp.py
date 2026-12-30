"""cmp.py M0 M3 SOURCE: show differing values beside the call in the source that made them."""
import sys,struct,re
a,b=[open(f,'rb').read() for f in sys.argv[1:3]]
a,b=[struct.unpack('>%dI'%(len(x)//4),x[:len(x)//4*4]) for x in (a,b)]
src=open(sys.argv[3],encoding='latin1').read(); marks=[]
for l in src.split('\n'):
    if l.startswith('#'): continue
    for m in re.finditer(r'(?<![A-Za-z_])(T|LS|P|S|T2|L)\(',l):
        d=0
        for j in range(m.end()-1,len(l)):
            d+=(l[j]=='(')-(l[j]==')')
            if d==0: break
        marks.append(l[m.start():j+1])
def s(v): return str(v-(1<<32)) if v>0xFFFFFF00 else ('%X'%v if v<0x10000 and v<10 else '$%X'%v)
def split(t):
    o=[];cur=None
    for v in t:
        if v>>24==0x7A: cur=[v&0xFFFFFF,[]];o.append(cur)
        elif cur: cur[1].append(v)
    return o
A,B=split(a),split(b);n=0
print('longs',len(a),len(b),'calls',len(A),len(B))
for x,y in zip(A,B):
    if x!=y:
        n+=1; print(f"{marks[x[0]] if x[0]<len(marks) else x[0]:60}  M0 {' '.join(map(s,x[1]))} | M3 {' '.join(map(s,y[1]))}" + ('' if x[0]==y[0] else '  TAGS DIFFER'))
print('calls that differ',n)
