// golden/first.json as one line of numbers a node, for the Rust checker:
// fn, 24 ints, 24 floats (as bit patterns), then in1/in2/out as (id h w c offset bytes), weights (offset bytes), bias (offset bytes).
const fs = require("fs");
const nodes = JSON.parse(fs.readFileSync("golden/first.json"));
const bits = (f) => { const b = Buffer.alloc(4); b.writeFloatLE(f); return b.readUInt32LE(); };
const t = (m, d) => m ? [m.id, m.h, m.w, m.c, d[0], d[1]] : [0, 0, 0, 0, 0, 0];
const lines = nodes.map((n) => [n.fn, ...n.ints, ...n.ints.map((v) => v >>> 0), ...t(n.in1, n.in1Data || [0, 0]), ...t(n.in2, n.in2Data || [0, 0]), ...t(n.out, n.outData), ...(n.wData || [0, 0]), ...(n.bData || [0, 0])].join(" "));
fs.writeFileSync("golden/first.txt", lines.join("\n") + "\n");
console.log(lines.length, "nodes written");
