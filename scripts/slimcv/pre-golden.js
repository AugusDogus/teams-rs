// Reference data for what happens before the network: the planes, the
// region of interest and the previous mask as the core is given them, and
// the input tensor it makes of them. golden/pre.txt + golden/pre-*.bin
const fs = require("fs");
const { load } = require("./lib.js");
(async () => {
  let m = null;
  const ctx = await load({
    enter: (f, a, c) => {
      if (f === 813) {
        const [core, y, uv, w, h, ys, uvs, mode] = a;
        const o = c.i32(core, 130);
        m = { core, w, h, ys, uvs, mode, roi: c.i32(core + 172, 4), prev: { h: o[52], w: o[53], c: o[54], data: o[57] } };
        fs.writeFileSync("golden/pre-y.bin", c.u8(y, ys * h));
        fs.writeFileSync("golden/pre-uv.bin", c.u8(uv, uvs * (h >> 1)));
        fs.writeFileSync("golden/pre-prev.bin", c.u8(m.prev.data, m.prev.h * m.prev.w * m.prev.c * 4));
      }
      if (f === 925) { m.work = [a[1], a[2]]; m.roi925 = c.i32(a[4], 4); m.frame925 = c.i32(a[0], 8); }
      if (f === 975) {
        const t = c.i32(m.core + 408, 8);
        m.tensor = { h: t[1], w: t[2], c: t[3] };
        fs.writeFileSync("golden/pre-t0.bin", c.u8(t[6], t[1] * t[2] * t[3] * 4));
      }
    },
  });
  ctx.run(4, 1, 1280, 720, process.argv.slice(2), (n) => n === process.argv.length - 3);
  console.log(JSON.stringify(m));
  fs.writeFileSync("golden/pre.txt", [m.w, m.h, m.ys, m.uvs, m.mode, ...m.roi925, ...m.work, m.prev.h, m.prev.w, m.prev.c, m.tensor.h, m.tensor.w, m.tensor.c].join(" ") + "\n");
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
