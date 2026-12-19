// Build the offline chart from the published samples. Run with --check in CI.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';

const index = 'site/index.html';
const html = readFileSync(index, 'utf8');
const check = process.argv.includes('--check');
const version = check ? html.match(/data-benchmark="([0-9.]+)"/)?.[1] : process.argv[2];
assert.match(version ?? '', /^\d+\.\d+\.\d+$/, 'Use --check or pass the measured version');
if (check && process.argv[3]) assert.equal(version, process.argv[3], 'Chart points to another release');
const source = 'linux-' + version + '.json';
const raw = JSON.parse(readFileSync('site/stories/' + source));
assert.deepEqual(raw.review, {}, 'Review the flagged measurements before publishing');
assert.equal(raw.release.version, version);
assert.match(raw.release.commit, /^[a-f0-9]{40}$/);
assert.match(raw.release.archive_sha256, /^[a-f0-9]{64}$/);
assert.match(raw.date_utc, /^\d{4}-\d{2}-\d{2}$/);
const date = new Date(raw.date_utc).toLocaleDateString('en-US', { dateStyle: 'long', timeZone: 'UTC' });
const output = 'site/stories/measurements.js';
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
    const rows = raw.clients[id][workload];
    return round(median(rows.map(row => row[metric]), 3) / scale, decimals);
  });
  return {
    ram: series('pss_bytes', 1, mib),
    cpu: series('cpu_percent', 3),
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
    assert(update_ms[0] > 0 && update_ms[0] < 150);
    const edges = [0, ...update_ms.filter(t => t > 0 && t < 150), 150];
    return edges.slice(1).map((t, i) => t - edges[i]);
  });
  return round(gaps.sort((a, b) => a - b)[Math.ceil(0.95 * gaps.length) - 1]);
}
assert.equal(raw.seconds_per_sample, 30);
samples(raw.elapsed_seconds, 121).forEach((t, i) => assert(Math.abs(t - 60 * i) < 1));
const growth = clients.map(id => samples(raw.clients[id].growth_pss_bytes, 121));
const readings = {
  idle: resources('idle'),
  after: growth.map(rows => round(rows.at(-1) / mib)),
  change: growth.map(rows => round((rows.at(-1) - rows[0]) / mib)),
  launch: clients.map(id => round(median(raw.clients[id].launch_ms, 5) / 1000, 2)),
  ...Object.fromEntries(['switch', 'typing', 'wheel'].map(key => [
    key, clients.map(id => round(median(raw.clients[id][key + '_ms'], 15))),
  ])),
  gaps: clients.map(id => scrollGaps(raw.clients[id].scroll_bursts)),
  scrolling: resources('scrolling'),
  call: resources('video_call'),
};
const js = '// Generated from ' + source + ' by scripts/bench-site.mjs\nconst linuxReadings = ' + JSON.stringify(readings) + ';\n';
const summary = `<p data-benchmark="${version}">Three clients, one Teams account, one Linux machine running Xwayland. We tested <a href="https://github.com/AugusDogus/teams-rs/commit/${raw.release.commit}">teams.rs ${version}</a> on ${date}.</p>`;
const link = `<a data-samples href="stories/${source}">`;
function replaceOne(text, pattern, replacement) {
  assert.equal(text.match(pattern)?.length, 1, 'Expected one benchmark marker');
  return text.replace(pattern, replacement);
}
const updated = replaceOne(
  replaceOne(html, /<p data-benchmark="[^"]+">.*?<\/p>/g, summary),
  /<a data-samples href="[^"]+">/g, link,
);
if (check) {
  assert.equal(readFileSync(output, 'utf8'), js, 'Rebuild the chart with bun scripts/bench-site.mjs VERSION');
  assert(html === updated, 'Benchmark attribution differs from the measured release');
} else {
  writeFileSync(output, js);
  writeFileSync(index, updated);
}
