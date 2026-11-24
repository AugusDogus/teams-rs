# The file's weight layouts against the running module's, for both models (golden/first.json = frame 0: 71 nodes of the bgr model, then the main one's 138).
import struct, json
m = open('mem.bin', 'rb').read()
nodes = json.load(open('golden/first.json'))
blob = open('golden/first.bin', 'rb').read()
def load(base):
    p = [base + 16]
    def i32():
        v = struct.unpack_from('<i', m, p[0])[0]; p[0] += 4; return v
    n = i32(); [i32() for _ in range(5)]
    def tensor():
        count = i32()
        if count <= 0: return None
        bits = i32(); at = p[0]; p[0] += count * bits // 8
        return list(struct.unpack_from('<%df' % count, m, at))
    layers = []
    for k in range(n):
        f = [i32() for _ in range(16)]
        if f[0] == 13: w = tensor(); assert i32() == 0; b = None
        else: w = tensor(); b = tensor()
        layers.append((f, w, b))
    return layers
for name, base, part in (('bgr', 1099760, nodes[:71]), ('main', 7156, nodes[71:])):
    run = [l for l in load(base) if l[0][0] != 13]
    assert len(run) == len(part), (len(run), len(part))
    tally = {}
    for node, (f, w, b) in zip(part, run):
        if node['fn'] != 924: tally[('fn', node['fn'], 'type', f[0])] = tally.get(('fn', node['fn'], 'type', f[0]), 0) + 1; continue
        rw = list(struct.unpack_from('<%df' % (node['wData'][1] // 4), blob, node['wData'][0]))
        cout, cin, kh, kw, groups = f[5], f[6], f[7], f[8], f[13]
        how = 'other'
        if rw == w: how = 'same'
        elif groups == cin and kh == 3:
            # file [c][ky][kx] -> runtime [ky][kx][c]?
            if all(w[c * 9 + k] == rw[k * cin + c] for c in range(cin) for k in range(9)): how = 'file [c][tap] -> runtime [tap][c]'
        elif kh == 3:
            per = cin * 9
            if all(w[o * per + c * 9 + k] == rw[o * per + k * cin + c] for o in range(cout) for c in range(cin) for k in range(9)): how = 'file [o][c][tap] -> runtime [o][tap][c]'
            elif sorted(w) == sorted(rw): how = 'permuted otherwise'
        key = ('kind', node['ints'][11], 'act', node['ints'][12], 'k', kh, 'stride', f[9], 'groups', 'dw' if groups == cin and groups > 1 else groups, 'fileact', f[14], how, 'bias', 'same' if b == list(struct.unpack_from('<%df' % (node['bData'][1] // 4), blob, node['bData'][0])) else 'DIFF')
        tally[key] = tally.get(key, 0) + 1
    print(name)
    for k, v in sorted(tally.items(), key=str): print(' ', v, *k)
