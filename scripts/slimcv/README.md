# Tools for the camera segmentation's native port

The official Teams web client cuts the caller out of the camera's picture
with a WebAssembly module (Microsoft's SlimCV). `crates/slimcv` runs that
module as it is; `crates/slimcv/src/native` is the same work written in
Rust, checked against the module value for value. These are the tools that
check was made with. Nothing of Microsoft's is here: each works on the
module and its loader script fetched from the web client's CDN (their names
are in `crates/matting/src/pack.rs`), in a directory of your own.

- `harness.js`: frames through the module under Node (the first proof it
  runs outside a browser).
- `wrap2.py`: from `wasm2wat --generate-names` output, a copy of the module
  in which every function reports its entry (with its arguments) and exit;
  `lib.js` loads that copy under the official loader with hooks on them.
- `golden.js` + `flatten.js`: every network node of one frame with its
  fields, weights, inputs and outputs (`golden/net.*`); `pre-golden.js`:
  the planes, the region of interest, the previous mask and the input
  tensor made of them (`golden/pre*`). `cargo run -p teams-slimcv --example
  native_check -- golden` then compares the port with them.
- `first-golden.js` + `first-flatten.js`: the same for the first frame,
  where the second model runs too (`golden/first.*`).
- `gs-golden.js`, `blur-golden.js`: each step of the guided filter and of
  the blur, with what it read and wrote.
- `e2e-golden.js`: whole runs (many frames, an empty room, a picture,
  other sizes) with a digest of every frame and mask the module gave;
  `cargo run --release -p teams-slimcv --example native_run -- MODULE.wasm
  golden/e2e-TAG` holds the port against them.
- `memimg.py` (the module's memory as its data segments leave it),
  `slimmodel.py` (a model in it, decoded), `cmpmodel*.py` (the file's
  layers against the running module's): how the model format was read.
- `track.js`, `model-desc.js`, `direct.js`, `blur-args.js`, `conv-args.js`:
  the tracker's state frame by frame, the model's size getters, a
  function's direct calls, the blur's and the colour conversions' settings.
- `post-trace.js`: the calls after the network, with arguments.
- `consts.py`: a function's vector constants and lane shuffles in code
  order; `export.py`: a copy of the module with an inner function exported.
- `NOTES.md`: what was learnt of the module, function by function (numbers
  are WebAssembly function indexes of build e65a9e76).

They want `wabt` (wasm2wat, wat2wasm, and wasm-decompile from 1.0.37 for
reading), Node 22, and test frames as raw RGBA.
