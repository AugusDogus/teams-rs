// The calls after the network, with their arguments and what the
// pointer-like ones point at.
const { load } = require("./lib.js");
(async () => {
  let depth = 0, show = 0;
  const skip = new Set([54, 161, 146, 195, 38, 44, 126, 130, 184, 43, 105, 107, 448, 447, 541, 556]);
  const ctx = await load({
    enter: (f, a, c) => {
      if (f === 495 || f === 477 || f === 311) show++;
      if (show && !skip.has(f)) {
        const size = c.mem().byteLength;
        const peek = a.slice(0, 6).map((p) => (p > 65536 && p < size - 64 && p % 4 === 0 ? "{" + c.i32(p, 7).join(",") + "}" : "")).filter(Boolean).slice(0, 3).join(" ");
        console.log("  ".repeat(depth) + `f${f}(${a.slice(0, 9).join(", ")}) ${peek}`.slice(0, 300));
      }
      if (show) depth++;
    },
    exit: (f) => { if (show) depth--; if (f === 495 || f === 477 || f === 311) show--; },
  });
  ctx.run(4, +process.argv[2], 1280, 720, process.argv.slice(3), (n) => n === process.argv.length - 4);
})().catch((e) => { console.error("FAILED:", e); process.exit(1); });
