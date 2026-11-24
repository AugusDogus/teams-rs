// Reference data from the running module: for one steady frame, every
// network node in run order with its fields, its weights, and the tensors
// it read and wrote. golden/net.json + golden/net.bin (float32/raw bytes).
const fs = require("fs");
globalThis.self = globalThis;
let ready;
const initialised = new Promise((ok) => { ready = ok; });
self.postMessage = (m) => { if (m.message === "WasmInitialized") ready(); };
self.importScripts = () => {};
const RUN = new Set([924, 870, 863, 892, 905, 866]);
let on = false, inst = null;
const nodes = [], blobs = []; let offset = 0;
const mem = () => inst.exports.F.buffer;
const keep = (ptr, bytes) => { const b = Buffer.from(new Uint8Array(mem(), ptr, bytes)); blobs.push(b); const at = offset; offset += b.length; return [at, b.length]; };
const ints = (p, n) => Array.from(new Int32Array(mem(), p, n));
const floats = (p, n) => Array.from(new Float32Array(mem(), p, n));
const tensor = (p) => { if (!p) return null; const t = ints(p, 8); return { id: p, h: t[1], w: t[2], c: t[3], n: t[4], data: t[6], raw: t }; };
const size = (t) => t.h * t.w * t.c * 4;
const stack = [];
const instantiate = WebAssembly.instantiate;
WebAssembly.instantiate = async (bytes, imports) => {
  imports.a.EN = (f, a) => {
    if (!on || !RUN.has(f)) return;
    a >>>= 0;
    const s = ints(a, 24), i1 = tensor(s[1]), i2 = tensor(s[2]);
    const node = { fn: f, at: a, ints: s, floats: floats(a, 24), in1: i1 && { id: i1.id, h: i1.h, w: i1.w, c: i1.c }, in2: i2 && i2.h > 0 && i2.h < 4096 ? { id: i2.id, h: i2.h, w: i2.w, c: i2.c } : null };
    // the inputs as they are when the node starts
    node.in1Data = i1 ? keep(i1.data, size(i1)) : null;
    node.in2Data = node.in2 ? keep(i2.data, size(i2)) : null;
    if (f === 924) {
      const w = s[16] ? tensor(ints(s[16], 1)[0]) : null, b = s[17] ? tensor(ints(s[17], 1)[0]) : null;
      if (w) { node.weights = { raw: w.raw }; }
      if (b) { node.bias = { raw: b.raw }; }
      node.wPtr = w ? w.data : 0; node.bPtr = b ? b.data : 0;
    }
    stack.push(node);
  };
  imports.a.EX = (f) => {
    if (!on || !RUN.has(f)) return;
    const node = stack.pop(), out = tensor(node.ints[3]);
    node.out = { id: out.id, h: out.h, w: out.w, c: out.c };
    node.outData = keep(out.data, size(out));
    nodes.push(node);
  };
  const r = await instantiate(bytes, imports); inst = r.instance || r; return r;
};
let src = fs.readFileSync("precompiled-wasmcv-web-worker-inner-3c1ce8a5c1364e66.js", "utf8");
src = src.replace("class u{constructor(){this.slimCVWasm=new e.SlimCVWasm}", "class u{constructor(){this.slimCVWasm=new e.SlimCVWasm;self.__slim=this.slimCVWasm}");
const chunks = [];
globalThis.webpackChunk_msteams_react_web_client = { push: (c) => chunks.push(c) };
new Function(src).call(globalThis);
const mods = chunks[0][1];
mods[Object.keys(mods)[0]]({ exports: {} });
const wasm = fs.readFileSync("wrapped.wasm");
self.onmessage({ data: { message: "InitializeWasm", wasmModule: wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength), useSharedArrayBuffer: false } });
(async () => {
  await initialised;
  const api = self.__slim.segmentationApi, mod = self.__slim.slimCVModule;
  const [W, H] = [1280, 720];
  mod.updateMask = () => {};
  self.__slim.setFrameType(4);
  api.SetVideoEffect(1, 0.5);
  const frames = process.argv.slice(2);
  frames.forEach((f, n) => {
    const data = fs.readFileSync(f);
    const p = api.GetFramePointer(4, W, H, W, H);
    new Uint8Array(mod.HEAPU8.buffer, p, data.length).set(data);
    on = n === frames.length - 1;
    api.SegmentFrame(); on = false;
  });
  // weights and biases, once the frame is done (they do not change)
  for (const node of nodes) {
    if (node.fn !== 924) continue;
    if (node.wPtr) node.wData = keep(node.wPtr, node.weights.raw[7]);
    if (node.bPtr) node.bData = keep(node.bPtr, node.bias.raw[7]);
  }
  fs.mkdirSync("golden", { recursive: true });
  fs.writeFileSync("golden/net.bin", Buffer.concat(blobs));
  fs.writeFileSync("golden/net.json", JSON.stringify(nodes));
  const kinds = {};
  for (const n of nodes) { const k = n.fn === 924 ? `924/${n.ints[11]}/act${n.ints[12]}` : `${n.fn}`; kinds[k] = (kinds[k] || 0) + 1; }
  console.log(nodes.length, "nodes;", JSON.stringify(kinds));
  console.log("bytes", offset);
  for (const i of [0, 1, 3]) { const n = nodes[i]; console.log(i, "weights tensor", JSON.stringify(n.weights && n.weights.raw), "bias", JSON.stringify(n.bias && n.bias.raw), "ints[4..10]", n.ints.slice(4, 11).join(","), "ints[18..23]", n.ints.slice(18, 24).join(","), "floats[18..21]", n.floats.slice(18, 22).join(",")); }
  for (const n of nodes.filter((n) => n.fn !== 924).filter((n, i, a) => a.findIndex((m) => m.fn === n.fn) === i)) console.log("fn", n.fn, "ints", n.ints.slice(0, 16).join(","), "floats[8..13]", n.floats.slice(8, 14).join(","), "in1", JSON.stringify(n.in1), "in2", JSON.stringify(n.in2), "out", JSON.stringify(n.out));
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
