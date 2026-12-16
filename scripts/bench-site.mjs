// Build the offline chart from the published samples. Run with --check in CI.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';

const stories = new URL('../site/stories/', import.meta.url);
const source = 'linux-0.1.7.json';
const raw = JSON.parse(readFileSync(new URL(source, stories)));
const output = new URL('measurements.js', stories);
const clients = ['teams', 'teams-for-linux', 'chrome'];
const mib = 2 ** 20;
const round = (n, places = 1) => Math.round(n * 10 ** places) / 10 ** places;
function samples(values, count) {
  if (count !== undefined) assert.equal(values.length, count);
  assert(values.length && values.every(v => Number.isFinite(v) && v >= 0), 'Missing or invalid counter');
  return values;
}
function median(values, count) {
  const sorted = samples(values, count).toSorted((a, b) => a - b);
  return sorted[Math.floor(count / 2)];
}
function resources(workload) {
  const series = (metric, decimals = 1, scale = 1) => clients.map(id => {
    const client = workload[id];
    const value = round(median(client.samples.map(row => row[metric]), 3) / scale, decimals);
    const field = metric === 'pss_bytes' ? 'pss_mib' : metric;
    assert.equal(client['median_' + field], value, id + ' ' + field);
    return value;
  });
  return {
    ram: series('pss_bytes', 1, mib),
    cpu: series('cpu_percent', 2),
    gpu: series('gpu_percent', 3),
    vram: series('vram_mib'),
    wakes: series('switches_per_second'),
  };
}
function scrollGaps(bursts) {
  assert.equal(bursts.length, 24);
  const gaps = bursts.flatMap(({ input_ms, update_ms }) => {
    samples(input_ms, 6).forEach((t, i) => assert(Math.abs(t - i * 50) < 25));
    samples(update_ms).forEach((t, i) => assert(i === 0 || t > update_ms[i - 1]));
    // Include the wait for the first change and the tail of the upward
    // stroke. Each client has room for three steps before hitting the top.
    const edges = [0, ...update_ms.filter(t => t > 0 && t < 150), 150];
    return edges.slice(1).map((t, i) => t - edges[i]);
  });
  return round(gaps.sort((a, b) => a - b)[Math.ceil(0.95 * gaps.length) - 1]);
}
assert.equal(raw.seconds_per_sample, 30);
raw.growth.forEach(({ minute, elapsed_seconds }, i) => {
  assert.equal(minute, i);
  assert(Math.abs(elapsed_seconds - 60 * minute) < 1);
});
const growth = clients.map(id => samples(raw.growth.map(row => row.pss_bytes[id]), 121));
const readings = {
  idle: resources(raw.idle),
  after: growth.map(rows => round(rows.at(-1) / mib)),
  change: growth.map(rows => round((rows.at(-1) - rows[0]) / mib)),
  launch: clients.map(id => round(median(raw.chat[id].launch_ms, 5) / 1000, 2)),
  ...Object.fromEntries(['switch', 'typing', 'wheel'].map(key => [
    key, clients.map(id => round(median(raw.chat[id][key + '_ms'], 15))),
  ])),
  gaps: clients.map(id => scrollGaps(raw.chat[id].scroll_bursts)),
  scrolling: resources(raw.scrolling),
  call: resources(raw.video_call),
};
const js = '// Generated from ' + source + ' by scripts/bench-site.mjs\nconst linuxReadings = ' + JSON.stringify(readings) + ';\n';
if (process.argv.includes('--check')) assert.equal(readFileSync(output, 'utf8'), js, 'Rebuild the chart with bun scripts/bench-site.mjs');
else writeFileSync(output, js);
