# A copy of the module in which every function reports its entry (with up
# to 17 arguments, floats as their bits) and its exit.
import re
wat=open("m.wat").read()
types={m.group(1):(m.group(2) or "", m.group(3) or "") for m in re.finditer(r"\(type (\$t\d+) \(func(?: \(param ([^)]*)\))?(?: \(result ([^)]*)\))?\)\)",wat)}
nimp=len(re.findall(r"\(import \"a\" \"\w+\" \(func ",wat))
out=[];idx=nimp
pat=re.compile(r"^(\s*)\(func (\$[\w.$]+)((?: \(export \"[^\"]*\"\))*) \(type (\$t\d+)\)")
wrappers=[]
N=17
for l in wat.split("\n"):
    m=pat.match(l)
    if m:
        ind,name,exports,ty=m.groups()
        params,results=types[ty]
        ps=params.split()
        l=l.replace("(func "+name+exports+" (type "+ty+")","(func "+name+"_i (type "+ty+")",1)
        args=[]
        for k in range(N):
            if k<len(ps):
                t=ps[k]
                args.append({"i32":"local.get %d"%k,"f32":"local.get %d i32.reinterpret_f32"%k,"i64":"local.get %d i32.wrap_i64"%k,"f64":"local.get %d f32.demote_f64 i32.reinterpret_f32"%k}.get(t,"i32.const 0"))
            else: args.append("i32.const 0")
        body="    i32.const %d %s call $enter\n"%(idx," ".join(args))+"".join("    local.get %d\n"%k for k in range(len(ps)))+"    call %s_i\n    i32.const %d call $exit"%(name,idx)
        wrappers.append("  (func %s%s (type %s)%s%s\n%s)"%(name,exports,ty,(" (param "+params+")") if params else "",(" (result "+results+")") if results else "",body))
        idx+=1
    out.append(l)
wat="\n".join(out)
last=wat.rindex("\n  (table ")
wat=wat[:last]+"\n"+"\n".join(wrappers)+wat[last:]
imp=wat.index("(import ")
wat=wat[:imp]+'(import "a" "EN" (func $enter (param'+" i32"*(N+1)+')))\n  (import "a" "EX" (func $exit (param i32)))\n  '+wat[imp:]
open("wrapped2.wat","w").write(wat)
print("wrapped",len(wrappers))
