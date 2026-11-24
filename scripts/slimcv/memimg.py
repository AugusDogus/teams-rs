# memimg.py module.wasm out.bin: the module's memory as its data segments leave it
import sys
data = open(sys.argv[1], 'rb').read()
def leb(p, signed=False):
    r = s = 0
    while True:
        b = data[p]; p += 1
        r |= (b & 0x7f) << s; s += 7
        if not b & 0x80: break
    if signed and b & 0x40: r -= 1 << s
    return r, p
p = 8
segs = []
while p < len(data):
    sid = data[p]; p += 1
    size, p = leb(p)
    end = p + size
    if sid == 11:
        n, q = leb(p)
        for _ in range(n):
            flags, q = leb(q)
            if flags == 0:
                assert data[q] == 0x41; at, q = leb(q + 1, True); assert data[q] == 0x0b; q += 1
                ln, q = leb(q); segs.append((at, data[q:q+ln])); q += ln
            elif flags == 1:
                ln, q = leb(q); q += ln
            else:
                raise SystemExit("segment kind %d" % flags)
    p = end
top = max(at + len(b) for at, b in segs)
mem = bytearray(top)
for at, b in segs: mem[at:at+len(b)] = b
open(sys.argv[2], 'wb').write(mem)
print(len(segs), "segments, memory image", top, "bytes")
i = 0
while True:
    i = mem.find(b"SLIM_", i)
    if i < 0: break
    print(i, bytes(mem[i:i+16]))
    i += 1
