// Shared by the probes: the wrapped module loaded under the official
// loader, with hooks on any function's entry and exit.
const fs = require("fs");
exports.load = async (hooks, file = "wrapped2.wasm") => {
  globalThis.self = globalThis;
  let ready;
  const initialised = new Promise((ok) => { ready = ok; });
  self.postMessage = (m) => { if (m.message === "WasmInitialized") ready(); };
  self.importScripts = () => {};
  const ctx = { on: false, inst: null };
  const instantiate = WebAssembly.instantiate;
  WebAssembly.instantiate = async (bytes, imports) => {
    imports.a.EN = (f, ...args) => { if (ctx.on && hooks.enter) hooks.enter(f, args.map((a) => a >>> 0), ctx); };
    imports.a.EX = (f) => { if (ctx.on && hooks.exit) hooks.exit(f, ctx); };
    const r = await instantiate(bytes, imports); ctx.inst = r.instance || r; return r;
  };
  let src = fs.readFileSync("precompiled-wasmcv-web-worker-inner-3c1ce8a5c1364e66.js", "utf8");
  src = src.replace("class u{constructor(){this.slimCVWasm=new e.SlimCVWasm}", "class u{constructor(){this.slimCVWasm=new e.SlimCVWasm;self.__slim=this.slimCVWasm}");
  const chunks = [];
  globalThis.webpackChunk_msteams_react_web_client = { push: (c) => chunks.push(c) };
  new Function(src).call(globalThis);
  const mods = chunks[0][1];
  mods[Object.keys(mods)[0]]({ exports: {} });
  const wasm = fs.readFileSync(file);
  self.onmessage({ data: { message: "InitializeWasm", wasmModule: wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength), useSharedArrayBuffer: false } });
  await initialised;
  ctx.api = self.__slim.segmentationApi; ctx.mod = self.__slim.slimCVModule; ctx.slim = self.__slim;
  ctx.mem = () => ctx.inst.exports.F.buffer;
  ctx.i32 = (p, n) => Array.from(new Int32Array(ctx.mem(), p, n));
  ctx.f32 = (p, n) => Array.from(new Float32Array(ctx.mem(), p, n));
  ctx.u8 = (p, n) => Buffer.from(new Uint8Array(ctx.mem(), p, n));
  // frames through the module; `trace` says which frame the hooks are on for
  ctx.run = (type, effect, W, H, files, trace) => {
    ctx.mod.updateMask = (mask, frame, w, h, err) => { ctx.result = { mask, frame, w, h, err }; if (ctx.on && hooks.result) hooks.result(ctx.result, ctx); };
    ctx.slim.setFrameType(type);
    ctx.api.SetVideoEffect(effect, 0.5);
    files.forEach((f, n) => {
      const data = fs.readFileSync(f);
      const p = ctx.api.GetFramePointer(type, W, H, W, H);
      new Uint8Array(ctx.mod.HEAPU8.buffer, p, data.length).set(data);
      ctx.on = trace(n); ctx.frame = n;
      ctx.api.SegmentFrame(); ctx.on = false;
    });
  };
  return ctx;
};
