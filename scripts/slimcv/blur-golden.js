// Reference data for the blur (f477 and what it calls):
// golden/blur.json + golden/blur-<name>.bin, every picture packed (no stride).
//   node blur-golden.js W H frame.rgba...     (the last frame is the one dumped)
const fs = require("fs");
const { load } = require("./lib.js");
(async () => {
  const m = { pass: [], up: [], smooth: [] };
  const stack = [];
  let inside = 0;
  const tag = process.env.TAG || "blur";
  const dump = (name, buf) => fs.writeFileSync(`golden/${tag}-${name}.bin`, buf);
  const packed = (c, data, bytes, h, stride) => Buffer.concat(Array.from({ length: h }, (_, y) => c.u8(data + y * stride, bytes)));
  const view = (c, p) => { const [data, w, h, stride] = c.i32(p, 4); return { data, w, h, stride }; };
  const bytesOf = (c, p) => { const v = view(c, p); return packed(c, v.data, v.w, v.h, v.stride); };
  const planes = (c, p, name) => { const [y, uv, w, h, ys, uvs] = c.i32(p, 6); dump(`${name}-y`, packed(c, y, w, h, ys)); dump(`${name}-uv`, packed(c, uv, w, h / 2, uvs)); return [w, h]; };
  const ctx = await load({
    enter: (f, a, c) => {
      stack.push([f, a]);
      if (f === 477) { inside++; m.frame = planes(c, a[1], "in"); const v = view(c, a[2]); m.mask = [v.w, v.h]; dump("mask", bytesOf(c, a[2])); m.strength = c.i32(a[0], 160)[147]; }
      if (!inside) return;
      if (f === 153) { const v = view(c, a[0]); m.pass.push([v.w, v.h]); const n = m.pass.length - 1; dump(`pass${n}-src`, bytesOf(c, a[0])); dump(`pass${n}-weights`, bytesOf(c, a[2])); }
      if (f === 117) { m.up.push([a[1], a[2]]); dump(`up${m.up.length - 1}-src`, packed(c, a[0], a[1], a[2], a[3])); }
      if (f === 203) { const v = view(c, a[0]); m.smooth.push([v.w, v.h]); dump(`smooth${m.smooth.length - 1}-src`, bytesOf(c, a[0])); }
    },
    exit: (f, c) => {
      const [, a] = stack.pop();
      if (inside) {
        if (f === 128) dump("half-mask", bytesOf(c, a[1]));
        if (f === 153) dump(`pass${m.pass.length - 1}-dst`, bytesOf(c, a[1]));
        if (f === 117) dump(`up${m.up.length - 1}-dst`, packed(c, a[4], a[1] * 2, a[2] * 2, a[5]));
        if (f === 203) dump(`smooth${m.smooth.length - 1}-dst`, bytesOf(c, a[1]));
      }
      if (f === 477) { planes(c, a[3], "out"); inside--; }
    },
  });
  const [W, H] = [Number(process.argv[2]), Number(process.argv[3])];
  const files = process.argv.slice(4);
  ctx.run(4, 1, W, H, files, (n) => n === files.length - 1);
  fs.writeFileSync(`golden/${tag}.json`, JSON.stringify(m));
  console.log(JSON.stringify(m));
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
