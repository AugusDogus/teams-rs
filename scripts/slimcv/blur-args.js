// What the blur (f477) is called with: its object's settings and its arguments' structs.
const { load } = require("./lib.js");
(async () => {
  let seen = 0;
  const ctx = await load({
    enter: (f, a, c) => {
      if (f !== 477 || seen++) return;
      const o = c.i32(a[0], 160), of = c.f32(a[0], 160);
      console.log("args", a.slice(0, 4).join(" "));
      console.log("a[100..159]", o.slice(100).join(" "));
      console.log("a floats 145..155", of.slice(145, 156).join(" "));
      console.log("a bytes 596..608", Array.from(c.u8(a[0] + 596, 12)).join(" "));
      console.log("a[0..40]", o.slice(0, 40).join(" "));
      console.log("b", c.i32(a[1], 8).join(" "));
      console.log("c", c.i32(a[2], 8).join(" "));
      console.log("d", c.i32(a[3], 8).join(" "));
    },
    exit: () => {},
  });
  const effect = Number(process.argv[2]);
  ctx.run(4, effect, 1280, 720, process.argv.slice(3), (n) => n === 1);
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
