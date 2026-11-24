# The file's layers against the nodes the running module made of them (golden/net.json + net.bin).
import struct, json, sys
m = open('mem.bin', 'rb').read()
nodes = json.load(open('golden/net.json'))
blob = open('golden/net.bin', 'rb').read()
p = 7156 + 16
def i32():
    global p
    v = struct.unpack_from('<i', m, p)[0]; p += 4; return v
n, nin, nout, a, b, date = [i32() for _ in range(6)]
def tensor():
    global p
    count = i32()
    if count <= 0: return None
    bits = i32(); at = p; p += count * bits // 8
    return m[at:p]
layers = []
for k in range(n):
    f = [i32() for _ in range(16)]
    if f[0] == 13:
        w = tensor(); assert i32() == 0; bias = None
    else:
        w = tensor(); bias = tensor()
    layers.append((f, w, bias))
run = [l for l in layers if l[0][0] != 13]
print(len(run), 'layers that run;', len(nodes), 'nodes')
acts = {l[0][2]: l for l in layers if l[0][0] == 13}
same = perm = diff = 0
for i, (node, (f, w, bias)) in enumerate(zip(nodes, run)):
    line = [i, 'fn', node['fn'], 'type', f[0], 'file', f[3:16]]
    if node['fn'] == 924:
        rw = blob[node['wData'][0]:node['wData'][0] + node['wData'][1]]
        rb = blob[node['bData'][0]:node['bData'][0] + node['bData'][1]] if node.get('bData') else b''
        fw = struct.unpack('<%df' % (len(w) // 4), w); rwf = struct.unpack('<%df' % (len(rw) // 4), rw)
        if rw == w: same += 1; how = 'same'
        elif sorted(fw) == sorted(rwf[:len(fw)]) or sorted(fw) == sorted(x for x in rwf): perm += 1; how = 'permuted'
        else: diff += 1; how = 'DIFFERENT %d vs %d' % (len(w), len(rw))
        bsame = (bias or b'') == rb[:len(bias or b'')]
        line += ['weights', how, len(w) // 4, len(rw) // 4, 'bias same' if bsame else 'bias DIFF %d %d' % (len(bias or b''), len(rb)), 'kind', node['ints'][11], 'act', node['ints'][12], [round(x, 4) for x in node['floats'][18:20]]]
        nxt = acts.get(f[2] + 1)
        if nxt: line += ['next act layer', struct.unpack('<2f', nxt[1]), nxt[0][3:5]]
    else:
        line += ['ints8', node['ints'][8], node['ints'][11]]
    if i < 14 or how != 'same' and node['fn'] == 924 and i < 60 or i > 130 or node['fn'] != 924 and i < 80: print(*line)
print('weights same', same, 'permuted', perm, 'different', diff)
