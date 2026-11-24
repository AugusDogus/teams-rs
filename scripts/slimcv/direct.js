// direct.js F EFFECT W H frames...: what function F calls directly on the last frame, with arguments
const { load } = require("./lib.js");
(async () => {
  const stack = [];
  const F = Number(process.argv[2]);
  let depth = 0;
  const ctx = await load({
    enter: (f, a, c) => {
      stack.push(f);
      if (f === F && !depth) { depth = stack.length; console.log(`f${F}(${a.slice(0, 10).join(", ")})`); return; }
      if (depth && stack.length === depth + 1) console.log(`  f${f}(${a.slice(0, 9).join(", ")})`);
    },
    exit: (f) => { if (f === F && stack.length === depth) depth = 0; stack.pop(); },
  });
  const files = process.argv.slice(6);
  if (Number(process.argv[3]) === 16) {
    const [W, H] = [Number(process.argv[4]), Number(process.argv[5])];
    const p = ctx.api.GetBackgroundPointer(W, H);
    const bg = new Uint8Array(ctx.mod.HEAPU8.buffer, p, W * H * 4);
    for (let i = 0; i < W * H; i++) { bg[4 * i] = (i % W) & 255; bg[4 * i + 1] = ((i / W) | 0) & 255; bg[4 * i + 2] = 90; bg[4 * i + 3] = 255; }
    ctx.api.UpdateBackground(0);
  }
  ctx.run(4, Number(process.argv[3]), Number(process.argv[4]), Number(process.argv[5]), files, (n) => n === files.length - 1);
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
