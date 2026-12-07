"""Summarise a samply profile (saved with --unstable-presymbolicate) by source line.

    scripts/profile.sh --chip 65c02 --lines --runs 12      # records and reports

samply saves addresses; atos (macOS) turns them into inlined function names and
lines using the .dSYM. Usage: prof_report.py profile.json.gz path/to/binary
"""
import gzip, json, collections, subprocess, sys, os, re

def demangle(name):
    """Good enough for Rust v0 symbols: the function name and the chip."""
    if not name.startswith('_R'):
        return name
    for m in re.finditer(r'E(\d+)([A-Za-z_]\w*)', name):
        n = int(m.group(1))
        if n <= len(m.group(2)):
            chip = re.search(r'variant(\d+)(\w+)', name)
            chip = chip.group(2)[: int(chip.group(1))] if chip else ''
            return f'{m.group(2)[:n]}<{chip}>'
    return name[:60]
profile, exe = sys.argv[1], sys.argv[2]
dsym = exe + '.dSYM/Contents/Resources/DWARF/' + os.path.basename(exe)
p = json.load(gzip.open(profile))
t = p['threads'][0]
fr, st, sm = t['frameTable'], t['stackTable'], t['samples']
counts = collections.Counter()
total = 0
for stack, w in zip(sm['stack'], sm['weight'] or [1]*sm['length']):
    if stack is None: continue
    addr = fr['address'][st['frame'][stack]]
    counts[addr] += w or 1
    total += w or 1
BASE = 0x100000000
addrs = list(counts)
out = subprocess.run(['atos', '-o', dsym, '-l', hex(BASE), '-i'] + [hex(BASE + a) for a in addrs],
                     capture_output=True, text=True).stdout
# atos prints, per address, the inline chain innermost first, one per line, blank line between addresses
chains, cur = [], []
for line in out.split('\n'):
    if line.strip() == '':
        if cur: chains.append(cur); cur = []
    else:
        cur.append(line)
if cur: chains.append(cur)
if len(chains) != len(addrs):
    print('warning: chains', len(chains), 'addrs', len(addrs))
by_func, by_line, by_chain = collections.Counter(), collections.Counter(), collections.Counter()
def parse(l):
    m = re.match(r'(.*) \(in [^)]*\) \((.*?):(\d+)\)', l)
    return (m.group(1), m.group(2), int(m.group(3))) if m else (l, '?', 0)
for a, chain in zip(addrs, chains):
    n = counts[a]
    f, file, line = parse(chain[0])
    f = demangle(re.sub(r'<m6502::Cpu<m6502::variant::(\w+)>>::', r'Cpu::', f))
    by_func[f] += n
    by_line[f'{os.path.basename(file)}:{line}  {f}'] += n
# Where the small inlined helpers are called from: the next frame out.
by_caller = collections.Counter()
for a, chain in zip(addrs, chains):
    if len(chain) > 1:
        f, _, _ = parse(chain[0])
        if f in ('flag', 'replace<u8>', 'replace<bool>', 'decode', 'access', 'eq', 'set_flag'):
            g, gfile, gline = parse(chain[1])
            by_caller[f'{f}  <-  {demangle(g)} {os.path.basename(gfile)}:{gline}'] += counts[a]
print(f'{total} samples; {len(addrs)} distinct addresses')
print('\n== by innermost function')
for k, v in by_func.most_common(25): print(f'{100*v/total:5.1f}%  {k}')
print('\n== by source line')
for k, v in by_line.most_common(40): print(f'{100*v/total:5.1f}%  {k}')
print('\n== small helpers, by where they are called from')
for k, v in by_caller.most_common(15): print(f'{100*v/total:5.1f}%  {k}')
