// The tracker (f848) frame by frame: its settings, its state before and after, and what it calls directly.
const { load } = require("./lib.js");
(async () => {
  const stack = [];
  let obj = 0, depth = 0, first = true;
  const state = (c) => { const o = c.i32(obj, 52); return `state ${o[8]} box ${o.slice(9, 13).join(",")} count ${o[13]} moved ${c.f32(obj + 56, 1)[0].toFixed(4)} cd ${o[38]} n39 ${o[39]} reuse ${o[40]} frame ${o[41]} flags ${c.u8(obj + 168, 2).join("")} ring ${Array.from(c.u8(obj + 170, 16)).join("")} hist idx ${o[18]} cap ${o[19]} full ${o[20]} a2 ${o[2]} a3 ${o[3]}`; };
  const ctx = await load({
    enter: (f, a, c) => {
      stack.push(f);
      if (f === 848) {
        obj = a[0]; depth = stack.length;
        if (first) { first = false; console.log("settings", c.i32(a[13], 15).join(" "), "floats", c.f32(a[13], 15).map((v) => +v.toPrecision(4)).join(" ")); console.log("args h", a[7], "o", a[14], "p", a[15]); }
        console.log(`frame ${ctx.frame}: ${state(c)}`);
      } else if (depth && stack.length === depth + 1) {
        console.log(`  f${f}(${a.slice(0, 11).join(", ")})` + (f === 813 ? " box " + c.i32(a[8], 4).join(",") + " scale " + c.f32(obj, 0) : ""));
      }
    },
    exit: (f, c) => {
      stack.pop();
      if (f === 848) { console.log(`   after: ${state(c)}`); depth = 0; }
    },
  });
  const [W, H] = [Number(process.argv[2]), Number(process.argv[3])];
  const files = process.argv.slice(4);
  ctx.run(4, 1, W, H, files, () => true);
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
