#!/usr/bin/env python3
"""t_cas.py OLD NEW N [SEED]: CAS and CAS2 of t_m60.py's tests (M40=1 for the
68040) on Musashi (ORACLE) and two harness builds; counts, with the cycles
left out, how many differ from Musashi in each build and in which fields."""
import os, subprocess, sys
here = os.path.dirname(os.path.abspath(__file__))
old, new, n = sys.argv[1], sys.argv[2], sys.argv[3]
seed = sys.argv[4] if len(sys.argv) > 4 else '1'
rest = sys.argv[5:7]
src = open(os.path.join(here, 't_m60.py'), encoding='utf-8').read().split('\ndef run(')[0]
sys.argv = ['t_m60.py', n, seed] + rest
g = {'__file__': os.path.join(here, 't_m60.py')}
exec(compile(src, 't_m60.py', 'exec'), g)
X = g['X']
def is_cas(t):
    op = int(t.split()[38 + X], 16)
    return (op & 0xF9C0) == 0x08C0 and (op >> 9) & 3 != 0 and ((op >> 3) & 7) >= 2
tests = [t for t in g['tests'] if is_cas(t)]
flag = ['--m60'] if g['M60'] else ['--m40'] if g['M40'] else []
text = '\n'.join(tests) + '\n'
def run(cmd):
    return subprocess.run(cmd, input=text, capture_output=True, text=True).stdout.split('\n')
o = run([os.environ['ORACLE']])
a = run([old] + flag)
b = run([new] + flag)
def cut(line):
    f = line.split()
    if len(f) > 26: f[26] = '-'
    return f
from collections import Counter
for name, r in (('old', a), ('new', b)):
    bad = Counter()
    for i in range(len(tests)):
        x, y = cut(o[i]), cut(r[i])
        if x != y:
            fields = [j for j in range(min(len(x), len(y))) if x[j] != y[j]]
            bad[tuple(fields[:4])] += 1
            if os.environ.get('V') and fields == [19]:
                print('  sr', tests[i].split()[38 + X:41 + X], 'in', tests[i].split()[19], 'mus', x[19], name, y[19])
    print(name, 'tests', len(tests), 'differ from Musashi', sum(bad.values()), dict(bad.most_common(4)))
