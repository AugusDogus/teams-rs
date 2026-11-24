# slimmodel.py mem.bin offset: decode a SLIM_MODEL_2_0_0 (exploratory)
import struct, sys
m = open(sys.argv[1], 'rb').read()
p = int(sys.argv[2])
def i32():
    global p
    v = struct.unpack_from('<i', m, p)[0]; p += 4; return v
assert m[p:p+16] == b'SLIM_MODEL_2_0_0'; p += 16
n, nin, nout, a, b, date = [i32() for _ in range(6)]
print('layers', n, 'inputs', nin, 'outputs', nout, a, b, date)
def tensor():
    global p
    count = i32()
    if count <= 0: return (count, None)
    bits = i32()
    at = p; p += count * bits // 8
    return (count, bits, at)
kinds = {}
for k in range(n):
    start = p
    f = [i32() for _ in range(16)]
    typ = f[0]
    extra = None
    if typ == 13:
        w = tensor(); z = i32(); bias = None
        assert z == 0, (k, z, p)
    else:
        w = tensor(); bias = tensor()
    kinds[typ] = kinds.get(typ, 0) + 1
    if k < 12 or k > n - 6 or '-v' in sys.argv: print(k, start, f, 'w', w[:2], 'b', bias and bias[:2])
print('kinds', dict(sorted(kinds.items())))
print('end of layers at', p, 'next ints', struct.unpack_from('<24i', m, p))
