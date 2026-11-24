// The colour conversions' matrix choice and tables.
const { load } = require("./lib.js");
(async () => {
  const ctx = await load({
    enter: (f, a, c) => {
      if (f === 188) console.log("f188 src", c.i32(a[0], 4).join(" "), "dst", c.i32(a[1], 6).join(" "), "kind", c.u8(a[1] + 24, 1)[0]);
      if (f === 422) console.log("f422 src", c.i32(a[0], 6).join(" "), "kind", c.u8(a[0] + 24, 1)[0], "dst", c.i32(a[1], 4).join(" "));
      if (f === 338) console.log("f338", c.i32(a[0], 4).join(" "));
    },
    exit: () => {},
  });
  for (let at = 6624; at <= 6864; at += 16) console.log(at, ctx.i32(at, 4).join(" "));
  ctx.run(4, 1, 1280, 720, process.argv.slice(2), () => true);
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
