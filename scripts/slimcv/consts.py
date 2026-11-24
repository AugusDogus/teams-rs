# The vector constants and shuffles of one function, in the order its code has them.
import re,struct,sys
f=sys.argv[1]; start=int(sys.argv[2]) if len(sys.argv)>2 else 0
wat=open("m.wat").read()
a=wat.index("(func $f%s "%f); b=wat.index("(func $f%d "%(int(f)+1))
body=wat[a:b]
n=0
for m in re.finditer(r"v128\.const i32x4 (\S+) (\S+) (\S+) (\S+)|i8x16\.shuffle ((?:\d+ ?){16})|f32\.const (\S+)",body):
    n+=1
    if n<=start: continue
    if m.group(1):
        vals=[int(x,16) for x in m.groups()[:4]]
        fl=[struct.unpack("<f",struct.pack("<I",v))[0] for v in vals]
        same=len(set(vals))==1
        print(n,"const", ("%r x4"%fl[0] if same else fl), [hex(v) for v in vals] if not same or abs(fl[0])<1e-30 or abs(fl[0])>1e30 else "")
    elif m.group(5):
        idx=[int(x) for x in m.group(5).split()]
        if all(i%4==0 for i in idx[::4]) : print(n,"shuffle lanes",[i//4 for i in idx[::4]])
        else: print(n,"shuffle bytes",idx)
    else:
        print(n,"f32",m.group(6))
