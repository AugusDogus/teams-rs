// Reference data for the guided filter stage (f500 and what it calls):
// golden/gs.json + golden/gs-<name>.bin, every picture packed (no stride).
const fs = require("fs");
const { load } = require("./lib.js");
(async () => {
  const m = { halve: [], up: [], box: [] };
  const stack = [];
  let inside = 0;
  const dump = (name, buf) => fs.writeFileSync(`golden/gs-${name}.bin`, buf);
  // rows of `bytes` each from a picture with a stride in bytes
  const packed = (c, data, bytes, h, stride) => Buffer.concat(Array.from({ length: h }, (_, y) => c.u8(data + y * stride, bytes)));
  const view = (c, p) => { const [data, w, h, stride] = c.i32(p, 4); return { data, w, h, stride }; };
  const bytesOf = (c, p) => { const v = view(c, p); return packed(c, v.data, v.w, v.h, v.stride); };
  const floatsOf = (c, p) => { const v = view(c, p); return packed(c, v.data, v.w * 4, v.h, v.stride * 4); };
  const ctx = await load({
    enter: (f, a, c) => {
      stack.push([f, a]);
      if (f === 500) { inside++; m.args500 = a.slice(0, 9); }
      if (!inside) {
        if (f === 212) { m.copy = [c.i32(a[0], 6), c.i32(a[1], 6)]; }
        return;
      }
      if (f === 128) { const s = view(c, a[0]), d = view(c, a[1]); m.halve.push({ src: [s.w, s.h], dst: [d.w, d.h] }); dump(`halve${m.halve.length - 1}-src`, bytesOf(c, a[0])); }
      if (f === 795) {
        const v = view(c, a[0]); m.gf = { w: v.w, h: v.h, radius: a[4], eps: c.f32 ? a[7] : 0 };
        dump("gf-mask", bytesOf(c, a[0])); dump("gf-y", bytesOf(c, a[1])); dump("gf-u", bytesOf(c, a[2])); dump("gf-v", bytesOf(c, a[3]));
      }
      if (f === 94) { m.box.push({ mode: c.i32(a[0], 1)[0], radius: a[2] }); dump(`box${m.box.length - 1}-in`, floatsOf(c, a[1])); }
      if (f === 117) { m.up.push({ w: a[1], h: a[2] }); dump(`up${m.up.length - 1}-src`, packed(c, a[0], a[1], a[2], a[3])); }
      if (f === 793) {
        const o = c.i32(a[0], 6), y = view(c, a[1]), d = view(c, a[3]);
        m.apply = { w: y.w, h: y.h, pass: a[4] };
        dump("apply-uv", packed(c, o[1], y.w * 2, y.h, o[5])); dump("apply-y", bytesOf(c, a[1])); dump("apply-in", bytesOf(c, a[3]));
        for (let k = 0; k < 4; k++) dump(`apply-c${k}`, floatsOf(c, a[2] + 16 * k));
      }
      if (f === 206) { m.contrast = { w: a[1], h: a[2], level: a[4], mid: a[5], table: c.f32(6896, 7) }; dump("contrast-in", packed(c, a[0], a[1], a[2], a[3])); }
    },
    exit: (f, c) => {
      const [, a] = stack.pop();
      if (inside) {
        if (f === 128) dump(`halve${m.halve.length - 1}-dst`, bytesOf(c, a[1]));
        if (f === 795) for (let k = 0; k < 4; k++) dump(`gf-c${k}`, floatsOf(c, a[6] + 16 * k));
        if (f === 94) dump(`box${m.box.length - 1}-out`, floatsOf(c, a[1]));
        if (f === 117) dump(`up${m.up.length - 1}-dst`, packed(c, a[4], a[1] * 2, a[2] * 2, a[5]));
        if (f === 793) dump("apply-out", bytesOf(c, a[3]));
        if (f === 206) dump("contrast-out", packed(c, a[0], a[1], a[2], a[3]));
      }
      if (f === 500) inside--;
    },
  });
  ctx.run(4, 1, 1280, 720, process.argv.slice(2), (n) => n === process.argv.length - 3);
  fs.writeFileSync("golden/gs.json", JSON.stringify(m));
  console.log(JSON.stringify(m));
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
