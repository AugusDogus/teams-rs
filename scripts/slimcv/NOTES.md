# SlimCV port notes (kept here so the work survives a lost conversation)

Module: WasmCV-e65a9e764145d552.wasm; loader: precompiled-wasmcv-web-worker-inner-3c1ce8a5c1364e66.js
Function numbers are wasm function indexes (31 imports first), as in c/wasmcv.c (wasm2c) and V8 profiles.

## Known so far
- f338: swap bytes 0 and 2 of every 4-byte pixel in place (view struct: data, width, height, stride). PORTED, byte-exact (port.rs).
- f188: RGBA/BGRA -> YUV 4:2:0 (BT.709 limited coefficients 47/157/16 by default; tables at 6624..6864 by colour space id). 25% of a frame when fed RGBA.
- f924: the network. switch on node kind at node+44 (43 kinds known), recursive. Per frame: 106 nodes, kinds 9 (66), 13 (35), 14 (4), 22 (1); same sequence every frame. Order: see trace.js output.
- Profile (192 frames, RGBA in): f924 40%, f188 25%, f338 9%, f422 4.4%, f793 3.4%, f925 2.1%, f336 2%, f104 1.8%.
- Tools: wabt/ (wasm2c, wasm2wat, wat2wasm), harness.js (run under Node), trace.js + trace.py (instrumented copy), export.py (add exports), port-check.js.

## Frame call tree (RGBA in, blur): c/calltree-rgba-blur.txt (calls.js on wrapped.wasm, wrap.py)
f979 SegmentFrame method -> f930 -> f338 (swap R/B) ; f188 (BGRA->I420) ; f848->f813 (core) ; f477 ; f311 (f422 I420->BGRA + f338)
f813: f199, f925, f975 (the network: calls f924 once per node, plus f54 x2, f892, f866), f495 (after the network: f205/f549, f183, f500 = effect...)
Decompiled pseudocode: c/wasmcv.dcmp (wabt 1.0.37 wasm-decompile), index c/dindex.json, dshow.py F [from n] prints a function.

## The network (c/nodes.txt: every f924 node, c/calltree-full.txt: every call)
Input T0 = 96 high x 112 wide x 4 channels float (channel 3 = previous frame mask over the ROI, clamped 0..1). Output 96x112x1.
Runner f975: binds inputs/outputs, then for each node calls its virtual Run (vtable[0]) and times it (f54 = clock).
Node classes by Run function: f924 (kernels, kind at +44), f870 (x~25, residual add?), f892 (x3, upsample?), f905 (x3, concat?), f863 (x1), f866 (x1, last upsample?).
f924 node struct (ints): [1] input tensor, [2] second input, [3] output tensor, [11] kind, [12] activation (0 none, 4 = clamp 0..6? the float at [19] is 6.0), [14] in channels, [15] out channels, [16]-> weights tensor, [17]-> bias tensor, [8],[9] kernel h,w.
Tensor struct (ints): [1] height, [2] width, [3] channels, [6] data (float32, HWC).
Kinds: 9 = 1x1 conv (66), 13 = 3x3 depthwise (35), 14 = 3x3 conv stride 2 (4), 22 = last 8->1 (1).
Encoder 96x112 -> 48x56 -> 24x28 -> 12x14 -> 6x7, decoder back up with skips.

## Reference data: golden.js -> golden/net.json + golden/net.bin (138 nodes of one steady frame, with inputs, outputs, weights)
Node classes: f924 (kind 9 = 1x1 conv; 13 = 3x3 depthwise; 14 = 3x3 depthwise stride 2; 22 = last 8->1, activation 2), f870 add (24), f892 nearest 2x upsample (3), f905 channel concat (3), f866 2x upsample mode 0 (1), f863 (1, 6x7x208 -> same; unknown).
Weights tensor raw = [n, kh, kw, c, 1, 1, data, bytes]; 1x1: [cout,1,1,cin]; depthwise: [1,3,3,c]. Bias [1,1,1,cout].
Activations (node int [12] for f924, [8] for f870/f866): 0 none, 1 leaky (x max x*g), 2 sigmoid, 3 relu, 4 clamp to [g, h] (floats at [18],[19] for f924 = 0, 6; at [10],[11] for f870).
f870 add: scalar for the first (count & 3) values, then four at a time. f905: out = in1 channels then in2 channels per pixel. f892: each value to a 2x2 block.

## Kernel arithmetic order (for bit-exact results; f32x4 lanes are channels c..c+3)
1x1 conv (kind 9), cin f, cout m, weights [cout][cin], positions w = H*W. Per output: 4 lane sums L0..L3, lane j = channels j, j+4, .. added in rising order starting from the first product.
 reduce: E = L0+L1, O = L2+L3. If w is odd, position 0 alone: out = (E + bias) + O. Then positions in pairs (p, p+1): out[p] = (E + O) + bias ; out[p+1] = (E + bias) + O. Then clamp: min with hi first, then max with lo (act 4).
3x3 depthwise stride 1 (kind 13), zero pad 1, weights [ky][kx][c], bias b. w(ky,kx), in(row,col):
 top row: left ((w11*in00+b)+w12*in01)+w21*in10)+w22*in11 ; mid c: in(0,c-1)w10+b, +in(0,c)w11, +in(0,c+1)w12, +in(1,c-1)w20, +in(1,c)w21, +in(1,c+1)w22 ; right: in(0,W-2)w10+b, +in(0,W-1)w11, +in(1,W-2)w20, +in(1,W-1)w21
 mid row r: left: in(r-1,0)w01+b, +in(r-1,1)w02, +in(r,0)w11, +in(r,1)w12, +in(r+1,0)w21, +in(r+1,1)w22
   col partial P(c) = (in(r,c)w10 + in(r-1,c)w00) + in(r+1,c)w20   [made at column c, used at c+1]
   mid c: (P(c-1)+b), +in(r-1,c)w01, +in(r-1,c+1)w02, +in(r,c)w11, +in(r,c+1)w12, +in(r+1,c)w21, +in(r+1,c+1)w22
   right: (P(W-2)+b), +in(r-1,W-1)w01, +in(r,W-1)w11, +in(r+1,W-1)w21
 bottom row R: left: in(R-1,0)w01+b, +in(R-1,1)w02, +in(R,0)w11, +in(R,1)w12 ; mid c: in(R-1,c-1)w00+b, +in(R-1,c)w01, +in(R-1,c+1)w02, +in(R,c-1)w10, +in(R,c)w11, +in(R,c+1)w12 ; right: in(R-1,W-2)w00+b, +in(R-1,W-1)w01, +in(R,W-2)w10, +in(R,W-1)w11
 then the activation over each row (f_ad).
Shuffles: [0,2,4,6] and [1,3,5,7] pair lanes as (0+1),(2+3).
3x3 depthwise stride 2 (kind 14), even H and W, pad bottom/right only: out(j,k) centred on in(2j+1, 2k+1), rows d-1,d,d+1, cols c-1,c,c+1.
 general: in(d-1,c-1)w00+b, +in(d-1,c)w01, +in(d-1,c+1)w02, +in(d,c-1)w10, +in(d,c)w11, +in(d,c+1)w12, +in(d+1,c-1)w20, +in(d+1,c)w21, +in(d+1,c+1)w22
 last col: in(d-1,W-2)w00+b, +in(d-1,W-1)w01, +in(d,W-2)w10, +in(d,W-1)w11, +in(d+1,W-2)w20, +in(d+1,W-1)w21
 last row: in(H-2,c-1)w00+b, +in(H-2,c)w01, +in(H-2,c+1)w02, +in(H-1,c-1)w10, +in(H-1,c)w11, +in(H-1,c+1)w12 ; corner: in(H-2,W-2)w00+b, +in(H-2,W-1)w01, +in(H-1,W-2)w10, +in(H-1,W-1)w11
CORRECTION (verified bit-exact on all 66 nodes): 1x1 conv reduce is E = L0+L1, O = L2+L3; first of a pair: (E + O) + bias; second of a pair (and a lone position): (O + bias) + E.
Status: native/ (Rust) checks each node against golden: add, concat, nearest upsample, depthwise, depthwise stride 2, 1x1 conv all bit-exact (135 of 138 nodes). Left: kind 22 (last conv + sigmoid f_zb), f866, f863.
Sigmoid (f77 case 2, SIMD): A=|x|, s=A*A, P=(1+A)+((s*k)+j)*s with j=f32 bits 0x3f0e147b, k=0x3e126e98; sel = x<=0 ? P : 1/P; out = 1/(sel+1).
Kind 22 (last conv, cout 1): per position lanes over 8 channels, out = (O + bias) + E, then sigmoid over all.
f866 mode 0 (2x): row pass out[2x]=in[x], out[2x+1]=(in[x]+in[x+1])*0.5, last out[2W-1]=in[W-1]; column pass row[2y+1]=(row[2y+2]+row[2y])*0.5, last row copies the one above. Mode 1 is 0.25/0.75 bilinear (not used).

## MILESTONE (2026-11-24): the whole network is ported and bit-exact
native/ (cargo project): src/net.rs has every kernel; src/main.rs checks all 138 nodes of golden/ singly and chained from the first input: 138/138 bit-exact, final 96x112 mask identical.
f863 = per-channel multiply by a 1x1xC tensor (in2, id 4545376 in this run) then activation. f866 mode 0 and kind 22 as noted above.
Weights currently come from golden/ (dumped from the running module). Still to do: read them from Microsoft file natively (model format), or extract once.

## Next: around the network
1. Before: frame (I420) -> ROI -> 96x112x4 input (channel 3 = previous mask). In f813: f_rg (ROI), vtable[19] of the core object, then the function at a[89]/a[90] fills tensor a+408; the previous mask is sampled from a[57] (a[52]x a[53], ROI offsets a[43], a[44]).
2. After: output tensor a+444 -> f_qg -> copied into the previous-mask buffer -> f495 (mask clean-up, upscale, effect) -> f477 -> f311 (I420 -> BGRA).

## Before the network (values from one 1280x720 frame; pre.js, lib.js, wrapped2.wasm = every function reports 17 args)
f813(core, Y ptr, UV ptr, width, height, stride, stride, mode 8, .., scale 1.0, ..). The picture reaches it as NV12/I420 planes (Y then chroma at Y + w*h).
f199 gives the working size for the whole frame: 176 x 96 for 1280x720. Core ints [43..46] = the region of interest in that working frame (x 48, y 0, w 112, h 96): the network sees the ROI only.
Core+204 = previous-mask picture, working size (96 rows x 176): tensor ints [1]=h [2]=w [3]=c [6]=data. Core+408 = network input tensor (96x112x4), core+444 = its output tensor.
f925(out, 176, 96, 4, core+172, core+408, 0) fills the input tensor colour channels from the frame; f813 then fills channel 3 from the previous mask at (roi_y+row, roi_x+col), clamped to 0..1 (zero if no previous mask).

## Pre-processing ported (native/src/pre.rs), checked by main.rs against golden/pre-* (pre-golden.js)
f925 scaled path: each input pixel = 9 samples (3 rows x 3 cols at offsets 0.166667, 0.5, 0.833333 of a working pixel, times frame/working size), luma summed, U (even byte) and V (odd byte) summed from chroma row = row/2.
 y = sumY*0.001010069390758872 + -1.1454499959945679 ; u,v = sum*0.1111111119389534 + -128
 red = (y + u*-2.1093750547152013e-05) + v*0.012492968700826168 ; green = (y + u*-0.0030570311937481165) + v*-0.006394531112164259 ; blue = (u*0.015830468386411667 + y) + v*1.4062499758438207e-05
 tensor pixel = [blue, green, red, previous mask]. CAUTION: the decompiler prints a*(b/2) as "a * b / 2".
The ROI changes inside f813 before f925 (was [64,0,96,96] at entry, [48,0,112,96] at f925): the virtual call vtable[19] (f818?) updates it. Still to port: that ROI update and the working-size choice (f199).

## Committed to the repo (cde3135): crates/slimcv/src/native/{net,pre}.rs, examples/native_check.rs, scripts/slimcv (this file is copied there as NOTES.md; keep both in step)

## After the network (c/post-trace-blur.txt; post-trace.js prints calls with args and pointed-at structs)
In f813: f198 (f_qg) on the output tensor, the output copied into the previous-mask buffer at the ROI, then f495:
 f552(?, 176, 96, 176, mask 5086432, 176) ; f204(out, 176, 96, 1280, 720) -> person box in working coords {50,0,75,96,..} ; f205/f549(mask 176x96 -> 320x180 at 4145664) ; f183 ;
 f500(obj, view 564x720 of Y at x=352, ...): f128 x2 (halve 564x720 -> 282x360 -> 141x180), f795 = guided filter radius 6 at 141x180 over three planes (f237 sums, f149 products, f489), f94 x4, f793, f117, f206 ; f212.
Then in f930: f477 = the blur (f153 x6 down, f172 x3 with f117 up: 80 -> 160 -> 320 -> 640 -> 1280) and f311 = I420 -> BGRA (f422) + f338.

## f495 (mask clean-up), working resolution; settings struct = its 13th argument (module defaults, never changed by the web client)
settings bytes: [8]=1 temporal smoothing on, [16]=0 erosion off, [17]=0 smoothing off, [28]=1 dilation on (int [8]... see code), [52]=0; ints: [1]=3, [3]=0.05f, [5]=24, [6]=1.5f, [9]=3, [10]=0 (contrast here off), [14]=150, [16]=2.
1. u8 mask (core int [144]) = trunc(min(x*255, 255) max 0) of the float working mask (core [57], rows [52] x cols [53]).
2. temporal (history picture core+516: ints [130] h, [131] w, [135] data): o = pixels whose top bit differs between new and history; f = 1 + new pixels with top bit set; r = min(o/f, 1);
   k = settings float [3] (0.05): weight = k<=0 ? 1 : max(1 - r/k, 0) * -0.9 + 1 ; p = trunc(weight*65536) ; history = ((65536-p)*history + p*new) >> 16. If the history size differs it is reset to the new mask.
3. dilation f552(src history, w, h, stride, dst core [162], stride), once.
4. f204(out n, 176, 96, 1280, 720): person box -> full-res {363, 0, 545, 720, ...}. Then f238, f205 (mask -> 320x180 at core [180]), f183, f500 (guided filter), f212.
golden: post-golden.js -> golden/post.json, post-mask-f32, post-u8a, post-hist-before, post-gu-in (history after), post-gu-out (dilated), post-xg-in/out.
