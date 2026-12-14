// Build the offline chart from the published samples. Run with --check in CI.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';

const raw = JSON.parse(readFileSync(new URL('../site/stories/linux.json', import.meta.url)));
const output = new URL('../site/stories/measurements.js', import.meta.url);
const clients = ['teams-rune', 'teams-for-linux', 'chrome'];
const mib = 2 ** 20;
const round = (n, places = 1) => Math.round(n * 10 ** places) / 10 ** places;
function samples(values, count) {
  assert.equal(values.length, count);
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
    const field = metric === 'private_bytes' ? 'private_mib' : metric;
    assert.equal(client['median_' + field], value, id + ' ' + field);
    return value;
  });
  return {
    ram: series('private_bytes', 1, mib),
    cpu: series('cpu_percent', 2),
    gpu: series('gpu_percent', 3),
    vram: series('vram_mib'),
    wakes: series('switches_per_second'),
  };
}
const growth = clients.map(id => samples(raw.growth_private_bytes[id], 121));
const readings = {
  idle: resources(raw.idle),
  after: growth.map(rows => round(rows.at(-1) / mib)),
  change: growth.map(rows => round((rows.at(-1) - rows[0]) / mib)),
  launch: clients.map(id => round(median(raw.chat[id].launch_ms, 5) / 1000, 2)),
  ...Object.fromEntries(['switch', 'typing', 'wheel'].map(key => [
    key, clients.map(id => round(median(raw.chat[id][key + '_ms'], 15))),
  ])),
  gaps: clients.map((id, index) => {
    const gaps = raw.chat[id].scroll_gaps_ms;
    // The original captures have different numbers of visible updates.
    const sorted = samples(gaps, [80, 153, 149][index]).toSorted((a, b) => a - b);
    return round(sorted[Math.floor(0.95 * sorted.length)]);
  }),
  call: resources(raw.video_call),
};
const js = '// Generated from linux.json by scripts/bench-site.mjs\nconst linuxReadings = ' + JSON.stringify(readings) + ';\n';
if (process.argv.includes('--check')) assert.equal(readFileSync(output, 'utf8'), js, 'Rebuild the chart with bun scripts/bench-site.mjs');
else writeFileSync(output, js);
