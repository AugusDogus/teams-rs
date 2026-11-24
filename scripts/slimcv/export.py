# Give the module two more exports, so one of its inner functions can be
# called by itself: x338 (function 338).
import sys
d=open(sys.argv[1],"rb").read()
def leb(d,i):
    r=0;s=0
    while True:
        b=d[i];i+=1;r|=(b&0x7f)<<s;s+=7
        if b<0x80:break
    return r,i
def enc(n):
    out=b""
    while True:
        b=n&0x7f;n>>=7
        if n: out+=bytes([b|0x80])
        else: return out+bytes([b])
i=8;out=d[:8]
while i<len(d):
    sid=d[i];j=i+1;size,j=leb(d,j);body=d[j:j+size]
    if sid==7:
        n,k=leb(body,0)
        extra=b"".join(enc(len(name))+name+b"\x00"+enc(f) for name,f in [(b"x338",338)])
        body=enc(n+1)+body[k:]+extra
    out+=bytes([sid])+enc(len(body))+body
    i=j+size
open(sys.argv[2],"wb").write(out)
