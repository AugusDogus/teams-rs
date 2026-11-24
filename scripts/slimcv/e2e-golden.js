// Whole runs through the module, for the native pipeline to be held against:
//   node e2e-golden.js TAG EFFECT W H REPEAT frame.rgba...
// The frames are 1280x720 RGBA; they are brought to WxH by taking the nearest pixel, and the list is gone
// through REPEAT times. "blank" in the list is a frame with nobody in it. For effect 16 a picture is set first.
// golden/e2e-TAG/: frame-K.rgba (each distinct input), bg.rgba, steps.txt (a line a step: input K, digests of
// the frame and mask that came back, the tracker's state after), and the first and last steps' out/mask in full.
const fs = require("fs");
const { load } = require("./lib.js");
const digest = (b) => { let h = 0x811c9dc5; for (let i = 0; i < b.length; i++) h = Math.imul(h ^ b[i], 16777619); return (h >>> 0).toString(16).padStart(8, "0"); };
(async () => {
  const [tag, effect, W, H, repeat] = [process.argv[2], ...process.argv.slice(3, 7).map(Number)];
  const names = process.argv.slice(7);
  const dir = `golden/e2e-${tag}`;
  fs.mkdirSync(dir, { recursive: true });
  const resample = (src) => {
    if (W === 1280 && H === 720) return src;
    const out = Buffer.alloc(W * H * 4);
    for (let y = 0; y < H; y++) { const sy = Math.floor(y * 720 / H); for (let x = 0; x < W; x++) { const sx = Math.floor(x * 1280 / W); src.copy(out, (y * W + x) * 4, (sy * 1280 + sx) * 4, (sy * 1280 + sx) * 4 + 4); } }
    return out;
  };
  const blank = () => { const b = Buffer.alloc(W * H * 4); for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) { const i = (y * W + x) * 4; b[i] = 60 + ((x * 90 / W) | 0); b[i + 1] = 80 + ((y * 60 / H) | 0); b[i + 2] = 70; b[i + 3] = 255; } return b; };
  const frames = names.map((n) => (n === "blank" ? blank() : resample(fs.readFileSync(n))));
  frames.forEach((f, k) => fs.writeFileSync(`${dir}/frame-${k}.rgba`, f));
  let tracker = 0;
  const ctx = await load({ enter: (f, a) => { if (f === 848) tracker = a[0]; }, exit: () => {} });
  const { api, mod, slim } = ctx;
  let result = null;
  mod.updateMask = (mask, frame, w, h, err) => { result = { mask, frame, w, h, err }; };
  slim.setFrameType(4);
  api.SetVideoEffect(effect, 0.5);
  if (effect === 16) {
    const bg = Buffer.alloc(W * H * 4);
    for (let i = 0; i < W * H; i++) { bg[4 * i] = (i % W) * 255 / W; bg[4 * i + 1] = ((i / W) | 0) * 255 / H; bg[4 * i + 2] = 90 + (i % 7) * 20; bg[4 * i + 3] = 255; }
    fs.writeFileSync(`${dir}/bg.rgba`, bg);
    const p = api.GetBackgroundPointer(W, H);
    new Uint8Array(mod.HEAPU8.buffer, p, bg.length).set(bg);
    api.UpdateBackground(0);
  }
  const lines = [];
  const total = frames.length * repeat;
  ctx.on = true;
  for (let step = 0; step < total; step++) {
    const k = step % frames.length;
    const p = api.GetFramePointer(4, W, H, W, H);
    new Uint8Array(mod.HEAPU8.buffer, p, frames[k].length).set(frames[k]);
    result = null;
    api.SegmentFrame();
    if (!result || result.err) throw new Error(`step ${step}: ${result ? result.err : "no result"}`);
    const out = ctx.u8(result.frame, W * H * 4), mask = ctx.u8(result.mask, result.w * result.h);
    const o = ctx.i32(tracker, 14);
    lines.push([k, digest(out), digest(mask), result.w, result.h, o[8], o[9], o[10], o[11], o[12], o[13]].join(" "));
    if (step < 2 || step === total - 1) { fs.writeFileSync(`${dir}/out-${step}.rgba`, out); fs.writeFileSync(`${dir}/mask-${step}.bin`, mask); }
  }
  fs.writeFileSync(`${dir}/steps.txt`, [`${W} ${H} ${effect} ${frames.length}`, ...lines].join("\n") + "\n");
  console.log(tag, total, "steps; states", lines.map((l) => l.split(" ")[5]).join(""));
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
