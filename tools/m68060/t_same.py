#!/usr/bin/env python3
"""t_same.py OLD NEW N [SEED]: feed the tests of t_m60.py (same environment
variables: M40, M60, M60F, MMU, IRQ, FAULT, TRACE, ODD, MODE) to two builds of
the harness, one of the m68k-rs before a change and one after, and count the
lines that differ. 68030 and 68040 must give the same lines: the 68060 work
does not change them."""
import os, subprocess, sys
here = os.path.dirname(os.path.abspath(__file__))
old, new, n = sys.argv[1], sys.argv[2], sys.argv[3]
seed = sys.argv[4] if len(sys.argv) > 4 else '1'
src = open(os.path.join(here, 't_m60.py'), encoding='utf-8').read().split('\ndef run(')[0]
sys.argv = ['t_m60.py', n, seed]
g = {'__file__': os.path.join(here, 't_m60.py')}
exec(compile(src, 't_m60.py', 'exec'), g)
flag = ['--m60f'] if g['M60F'] else ['--m60'] if g['M60'] else ['--m40'] if g['M40'] else ['--m30']
text = '\n'.join(g['tests']) + '\n'
a = subprocess.run([old] + flag, input=text, capture_output=True, text=True).stdout.split('\n')
b = subprocess.run([new] + flag, input=text, capture_output=True, text=True).stdout.split('\n')
bad = [i for i in range(len(g['tests'])) if a[i] != b[i]]
print('tests', len(g['tests']), 'model', flag[0], 'different', len(bad))
for i in bad[:int(os.environ.get('SHOW', '3'))]:
    print(' in :', g['tests'][i]); print(' old:', a[i]); print(' new:', b[i])
