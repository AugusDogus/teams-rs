// Runs Microsoft Teams web client WasmCV module outside a browser, driven
// by its own worker script: frames in, masks out.
const fs = require("fs");
globalThis.self = globalThis;
let ready, failed;
const initialised = new Promise((ok, no) => { ready = ok; failed = no; });
self.postMessage = (m) => {
  if (m.message === "Log") console.log("[module]", m.output);
  else if (m.message === "WasmInitialized") ready();
  else if (m.message === "WasmInitializationFailed") failed(new Error(m.error));
};
self.importScripts = () => {};
let src = fs.readFileSync("precompiled-wasmcv-web-worker-inner-3c1ce8a5c1364e66.js", "utf8");
const hook = "class u{constructor(){this.slimCVWasm=new e.SlimCVWasm}";
if (!src.includes(hook)) throw new Error("the loader class is not where it was");
src = src.replace(hook, "class u{constructor(){this.slimCVWasm=new e.SlimCVWasm;self.__slim=this.slimCVWasm}");
const chunks = [];
globalThis.webpackChunk_msteams_react_web_client = { push: (c) => chunks.push(c) };
new Function(src).call(globalThis);
const mods = chunks[0][1];
mods[Object.keys(mods)[0]]({ exports: {} });
const wasm = fs.readFileSync("WasmCV-e65a9e764145d552.wasm");
self.onmessage({ data: { message: "InitializeWasm", wasmModule: wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength), useSharedArrayBuffer: false } });

(async () => {
  await initialised;
  const api = self.__slim.segmentationApi, mod = self.__slim.slimCVModule;
  console.log("api methods:", Object.getOwnPropertyNames(Object.getPrototypeOf(api)).join(" "));
  const [W, H, effect, frames] = [+process.argv[2], +process.argv[3], +process.argv[4], process.argv.slice(5)];
  let got = null;
  mod.updateMask = (maskPtr, framePtr, w, h, err) => {
    got = { w, h, err, mask: Buffer.from(new Uint8Array(mod.HEAPU8.buffer, maskPtr, w * h)), frame: Buffer.from(new Uint8Array(mod.HEAPU8.buffer, framePtr, 4 * w * h)) };
  };
  self.__slim.setFrameType(4);
  api.SetVideoEffect(effect, 0.5);
  if (effect & 16) {
    // A plain green room, in the frame format.
    const bp = api.GetBackgroundPointer(W, H);
    const bg = new Uint8Array(mod.HEAPU8.buffer, bp, 4 * W * H);
    for (let i = 0; i < W * H; i++) { bg[4 * i] = 32; bg[4 * i + 1] = 160; bg[4 * i + 2] = 64; bg[4 * i + 3] = 255; }
    api.UpdateBackground(0);
  }
  const times = [];
  for (let n = 0; n < frames.length; n++) {
    const rgba = fs.readFileSync(frames[n]);
    const p = api.GetFramePointer(4, W, H, W, H);
    if (!p) throw new Error("no frame buffer");
    new Uint8Array(mod.HEAPU8.buffer, p, rgba.length).set(rgba);
    got = null;
    const t0 = process.hrtime.bigint();
    const r = api.SegmentFrame();
    times.push(Number(process.hrtime.bigint() - t0) / 1e6);
    if (r !== 0 || !got) { console.log(`frame ${n}: SegmentFrame=${r}, callback=${!!got}`); continue; }
    fs.writeFileSync(`out/mask-${n}.gray`, got.mask);
    fs.writeFileSync(`out/frame-${n}.rgba`, got.frame);
    if (n === frames.length - 1) { const m = got.mask; let sum = 0, mx = 0; for (const v of m) { sum += v; if (v > mx) mx = v; } console.log(`last mask: mean ${(sum / m.length).toFixed(2)}, max ${mx}`); }
    if (n === 0) console.log(`result ${got.w}x${got.h} err=${got.err}; module says segmentation ${api.GetSegmentationDuration()} ms`);
  }
  const sorted = [...times].sort((a, b) => a - b);
  console.log(`SegmentFrame over ${times.length} frames: first ${times[0].toFixed(1)} ms, median ${sorted[sorted.length >> 1].toFixed(1)} ms, worst after the first ${Math.max(...times.slice(1)).toFixed(1)} ms`);
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
