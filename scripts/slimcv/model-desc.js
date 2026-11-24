// The model's description record (what its size getters read) and the calls of f199/f818 with results.
const { load } = require("./lib.js");
(async () => {
  let core = 0, seen = 0;
  const stack = [];
  const ctx = await load({
    enter: (f, a, c) => {
      stack.push(a);
      if (f === 813) core = a[0];
      if (f === 973 && !seen++) { const rec = c.i32(a[0] + 40, 2); console.log("record", rec.join(" "), "ints", c.i32(rec[0], 12).join(" "), "byte24", c.u8(rec[0] + 24, 1)[0]); }
      if (f === 818) console.log(`f818(${a.slice(1, 5).join(", ")}) box`, a[5] ? c.i32(a[5], 4).join(" ") : "none");
    },
    exit: (f, c) => {
      const a = stack.pop();
      if (f === 199) console.log("working size", c.i32(a[0], 2).join(" x "));
      if (f === 818) console.log("  roi", c.i32(core, 60).slice(43, 51).join(" "));
    },
  });
  const [W, H] = [Number(process.argv[2]), Number(process.argv[3])];
  const files = process.argv.slice(4);
  ctx.run(4, 1, W, H, files, () => true);
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
