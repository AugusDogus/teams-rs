// Reference data for the mask's clean-up after the network (f495 up to
// the guided filter): golden/post.json + golden/post-*.bin
const fs = require("fs");
const { load } = require("./lib.js");
(async () => {
  const m = { calls: [] };
  const stack = [];
  const dump = (name, buf) => fs.writeFileSync(`golden/post-${name}.bin`, buf);
  const ctx = await load({
    enter: (f, a, c) => {
      stack.push([f, a]);
      if (f === 495) {
        m.args495 = a.slice(0, 15);
        const core = a[0], o = c.i32(core, 200);
        m.core = { prev: [o[52], o[53], o[54], o[57]], u8a: o[144], u8b: o[153], u8c: o[162], i40: o[40], i49: o[49], i50: o[50], i180: o[180] };
        m.settings = Array.from(c.u8(a[12], 80));
        m.settingsInts = c.i32(a[12], 20);
        m.n = a[13]; m.o = c.i32(a[14], 4);
        dump("mask-f32", c.u8(o[57], o[52] * o[53] * o[54] * 4));
        m.hist = { h: o[130], w: o[131], data: o[135] };
        dump("hist-before", c.u8(o[135], o[130] * o[131]));
      }
      if (f === 552) { m.gu = a.slice(0, 6); dump("gu-in", c.u8(a[0], a[3] * a[2])); dump("u8a", c.u8(m.core.u8a, 176 * 96)); }
      if (f === 204) m.wg = a.slice(0, 5);
      if (f === 205) { m.xg = a.slice(0, 9); dump("xg-in", c.u8(a[0], a[3] * a[2])); }
      if (f === 500) { m.gs = a.slice(0, 9); m.gsStructs = a.slice(0, 4).map((p) => c.i32(p, 12)); }
    },
    exit: (f, c) => {
      const [, a] = stack.pop();
      if (f === 552) dump("gu-out", c.u8(a[4], a[5] * a[2]));
      if (f === 204) { m.wgOut = c.i32(a[0], 12); m.wgOutF = c.f32(a[0], 12); }
      if (f === 205) dump("xg-out", c.u8(a[4], a[7] * a[6]));
      if (f === 238) m.ei = [a.slice(0, 2), "ret?"];
    },
  });
  ctx.run(4, 1, 1280, 720, process.argv.slice(2), (n) => n === process.argv.length - 3);
  fs.writeFileSync("golden/post.json", JSON.stringify(m));
  console.log(JSON.stringify(m).slice(0, 1500));
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
