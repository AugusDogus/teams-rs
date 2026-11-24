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

## The guided filter (f500 = f_gs), ported + exact: native/refine.rs, gs-golden.js
Crop (inline in f495): pad = 8 if the box has pixels; left = max((x-8) floored to 4, 0), right = min((x+w+8) rounded up to 4, W), same vertically. Small mask crop = crop/4 in the (W/4)x(H/4) mask.
f183 zeroes the full mask; f500(obj, frame crop, small mask crop, out, radius q = settings[5]*min(W,H)/720, contrast settings[9]=3, second pass = settings[1]==4 (no), eps settings[6]=1.5); f212 copies the result into the full mask at the crop.
radius r = (q+2)/4, limited: m = max(min(h/4, w/4)/2, 1); r = m > r ? r : m-1.
f128 halve: 16 at a time avgr(avgr(a,b), avgr(c,d)) while x < n-15, the row's rest (a+b+c+d)>>2. Chroma (interleaved) halved by sums >> 2.
f795: 13 running sums a pixel (Y,U,V,mask, squares, YU,YV,UV, mask*Y,U,V), window sums by rows of a 17-row ring; 3x3 covariance solve; four at a time each table value is made a float before the subtraction, the row's tail subtracts as integers first. eps = 1.5*256.
f94 window mean of each coefficient plane in place (prefix sums a row, vertical running sum; three stretches of a row with different orders). f117 doubles (avgr cascade). f793 lays the fit at half size: sixteen at a time round-to-nearest with four different sum orders by (first/second eight, even/odd pixel), the rest truncates; result = min(existing, value). f206 sharpen table [1,1.5,2,3.25,5,8,12.5] at 6896: out = clamp((v*trunc(4t+.5) + trunc((128-128t)*4)) >> 2).

## The blur (f477 = f_jr), ported + exact for 1280x720: native/blur.rs, blur-golden.js
Object ints: [147] strength 28 (-> 4 levels), [152] float 0 (no temporal step), [153] mode 0, byte 603 0 (no tint). Args: frame planes {Y, UV, w, h, strides}, mask view, out planes.
1. mask halved (f128). 2. shrink by 16 (the br_table picks by frame/small ratio; 16 is the only one ported): 8x8 samples, weight 16-(mask>>4), every other luma row/column; value = trunc((1/W as f32) * sum); weight plane = W/4-16.
3. penalty-min of the weight plane (+64 beside, +90 cornerwise; rows clamped, columns dropped) -> "clear". 4. f153 x6: weighted 3x3 [1 2 1;2 4 2;1 2 1] mean, (sum + n/2)/n, by the clear weights then by the raw ones, Y U V each.
5. f172: Y doubled 4 times, U and V 3 times, a 3x3 smoothing (f203) after the first doubling of each. 6. mix: (mask*frame + (256-mask)*blur) >> 8, chroma by the mask at the pair's top-left pixel.
Effect 16 (a picture) does not call f477 at all: still to find.

## What drives it frame to frame (f848 = the tracker, f813 = one pass)
Settings (15 ints): 1 3 1 0.05f 0 24 1.5f 1 1 3 0 0 0 0 150. Orientation p = 0, scale o = 1.0.
Model record (object+40 -> ints): [3]=176 [4]=96 [7]=16 [8]=16, byte 24 = 1 (takes any size in steps of 16; min 32, max 16384).
Working size (f199): i = round(sqrt(trunc(scale*96*176) * H / W)); h = (i+8) floored to 16, clamped; w = h*W/H (ints), (w+8) floored to 16, clamped. 1280x720 -> 176x96; at scale 2 -> 256x144.
Region (f818), from a box in frame pixels: right = (16 + (x+w)*ww/W - 1) floored to 16, min ww, max 0; left = (ww*x/W) floored to 16, min ww-1, max 0; width = max(min(right-left, ww), 32); x = left unless it overflows. Same vertically. No box: the whole working frame.
The network's input is the region only (e.g. 96x96, 112x96, 128x96, 176x96): its size changes frame to frame.
Tracker state a[8]: 0 start (whole frame, scale 1), 1 nobody at scale 1 -> scale 2, 2 tracking (region) at scale 1, 3 tracking at scale 2, 4/5 a check pass from 3/2 (whole frame, other scale), 6 nobody at either: reuse the last mask for a frame, 7/8 never (settings[11] = 0).
 Thresholds of the caller's pixel count against the frame's area: 0.35, 0.25, 0.15, 0.05, 0.001. Scale doubles in states 1, 3, 5.
 Region box in states 2/3: last box grown by (w+h)/20+1 each side, clipped; kept in a ring of 50 with its union with the ring (stored too when it changes); the union is used, stretched to the frame's bottom (orientation 0).
 Every 150 frames in 2/3 (countdown a[38], unless the box covers 75% of the frame): one whole-frame pass with settle*5, then the region pass again in the same call. A ring of 16 flags counts tracked/untracked flips: 8 or more -> whole frame for good.
 In f813: previous-mask channel sampled from the working mask; after the network the working mask is zeroed and the output copied in at the region.

## The second model (the "bgr" one): every 150 frames (frame counter % settings[14]), f806
Core int [469] = a second model; f806 fills a 176x96x3 input (whole frame, f925 with 3 channels) and runs it: 71 nodes (56 kernels, 14 adds, 1 global mean f900) -> 1x1x208 at core+480.
That vector is the main network's second input: the channel scale node (f863) multiplies by it. Until it has run it is all ones.
New kernels there: f924 kind 20 (1x1 conv from 3 channels), kind 15 (3x3 stride 2 full conv 4 -> 40), activation 3 (relu), f900.

## The models in the file (memimg.py rebuilds the memory image from the data segments; slimmodel.py decodes; cmpmodel.py checks against golden)
Memory 7120: "SLIM_ARCHIVE_1_0", count 2, (offset, size) pairs: 36/1092604 and 1092640/1959120. A third model alone at 3058880 (86 layers, not used by segmentation).
"SLIM_MODEL_2_0_0", ints: layers, inputs, outputs, ?, ?, date. Then a layer = 16 ints: type, ?, index, in1, in2, cout, cin, kh, kw, sy, sx, pad, pad, groups, activation, ?; then two tensors (count, bits=32, floats; count 0 = none), except type 13 = one tensor and a zero.
 in refs: a layer index, or negative = model input (inputs + ref). Then input and output descriptors (44 bytes: name, ?, ref, w, h, c, ..).
 Types: 0 conv, 3 add, 5 nearest x2, 8 mean x2, 9 global mean, 13 clamp(lo, hi) of the layer before (the module folds it into that layer), 14 concat, 21 scale channels by in2.
 Model 1 = main (216 layers, 138 run; inputs "bgrm" 176x96x4 and a 1x1x208). Model 2 = the bgr one (111 layers, 71 run; output 1x1x208).
 1x1 weights are used as stored; depthwise 3x3 weights are reordered when loaded.

## The rest, ported and held against whole runs (native/track.rs, convert.rs; e2e-golden.js + examples/native_run.rs)
f188 frame -> planes (after f338 swaps red and blue): matrix kind 0: Y = ((25B + 129G + 66R + 128) >> 8) + 16 (at most 255); a 2x2 block's means: U = clamp((112B - 74G - 38R + 128) >> 8) ^ 128, V = clamp((-18B - 94G + 112R + 128) >> 8) ^ 128.
f422 planes -> frame: m = (Y-16)*9532 + 4096; R = (m + 13099V' - 22U') >> 13, G = (m - 6704V' - 3205U') >> 13, B = (m + 14V' + 16599U') >> 13, clamped (U', V' less 128).
Effect dispatch in f930 (object int [109]): 1 blur (f477, strength = max(min(W,H)/25, 3)), 16 a picture (f779 -> f336: (picture*(255-mask) + mask*frame) >> 8, each chroma byte by the mask at its own index in the even row).
The blur's levels follow from the strength: 3 (shrink by 8) for a shorter side of 225..424, 4 (by 16) for 425..824, 5 (by 32) for 825..1649. One shrink serves all three: side = 2^(levels-1) samples each way, the room's share = W*16/side^2 - 16; held against the module at 360, 480, 540, 720 and 1080 lines. Levels 2 and 6 up are not checked.
The second model's 3x3 stride-2 conv (kind 15): interior ((top[x]*w01 + top[x-1]*w00) + top[x+1]*w02), then each row's three taps left to right; edges sum as read onto zero; out = ((L2+L3) + bias) + (L0+L1).
Whole runs byte-identical: 192 blurred 720p frames (through the 150-pass refresh and a check pass), 48 with a picture, 26 with an empty room (states 0,1,6), 24 at 640x480, pictures at 640x360 and 1920x1080.
Speed (Ryzen 5950X, one core, 720p): port 15 ms blurred (convert 3.7, network 5.2, refine 2.4, blur 3.1), module on Wasmtime 8.
The build server's spike directory also keeps the small runners used throughout (not in the repo, they name its paths): check.sh (native_check + the crate's tests in the build container), run.sh TAGS (native_run over golden/e2e-TAG), ignored.sh (the app driver's ignored test with the pack and a frame), release.sh (the app's release build without the NVIDIA helper), watfn.sh N (a function's WebAssembly text).
