#!/usr/bin/env node
// Records every request, response body and WebSocket frame of an Electron
// app started with --remote-debugging-port into a HAR (with Chrome's
// `_webSocketMessages` extension), for as long as it runs. Attaches to
// every target (pages, workers, service workers) so nothing is missed.
//   teams-har-record.mjs --port 9222 --out /path/file.har
// The file is rewritten every minute and on exit (SIGTERM/SIGINT).
const args = Object.fromEntries(process.argv.slice(2).map((a, i, all) => a.startsWith("--") ? [a.slice(2), all[i + 1]] : []).filter(Boolean));
const port = Number(args.port || 9222);
const out = args.out || `teams-${new Date().toISOString().replace(/[:.]/g, "-")}.har`;
const MAX_BODY = Number(args["max-body"] || 8 * 1024 * 1024);
const fs = await import("node:fs");
const path = await import("node:path");

const entries = new Map(); // requestId -> entry under construction
const finished = [];       // completed HAR entries
const pages = new Map();   // targetId -> page
const sessions = new Map(); // sessionId -> targetId, one session per target
let nextId = 0;
const pending = new Map();
let ws;

function send(method, params = {}, sessionId) {
  const id = ++nextId;
  const msg = { id, method, params };
  if (sessionId) msg.sessionId = sessionId;
  ws.send(JSON.stringify(msg));
  return new Promise((resolve) => pending.set(id, resolve));
}
function headersOf(h) { return Object.entries(h || {}).map(([name, value]) => ({ name, value: String(value) })); }
function iso(ts) { return new Date(ts).toISOString(); }

function onEvent(method, p, sessionId) {
  switch (method) {
    case "Target.attachedToTarget": {
      const { sessionId: sid, targetInfo } = p;
      // A target reached twice (listed at start and auto-attached, or nested under
      // two parents) would report every request twice: keep one session per target.
      if ([...sessions.values()].includes(targetInfo.targetId)) { send("Target.detachFromTarget", { sessionId: sid }); break; }
      sessions.set(sid, targetInfo.targetId);
      if (targetInfo.type === "page") pages.set(targetInfo.targetId, { id: targetInfo.targetId, title: targetInfo.title, startedDateTime: new Date().toISOString() });
      send("Network.enable", { maxTotalBufferSize: 512 * 1024 * 1024, maxResourceBufferSize: 64 * 1024 * 1024 }, sid);
      // Dedicated workers hang off their page, not the browser: without this the
      // Teams data worker (chatsvc, csa, ups calls) is never attached and its
      // requests never reach the HAR (2026-10-01).
      send("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: false, flatten: true }, sid);
      send("Runtime.runIfWaitingForDebugger", {}, sid);
      console.error(`attached ${targetInfo.type} ${targetInfo.url.slice(0, 100)}`);
      break;
    }
    case "Target.detachedFromTarget": {
      sessions.delete(p.sessionId);
      break;
    }
    case "Network.requestWillBeSent": {
      const r = p.request;
      const e = entries.get(p.requestId) || { _requestId: p.requestId, _sessionId: sessionId, pageref: null, startedDateTime: iso(p.wallTime * 1000), time: 0, request: null, response: null, cache: {}, timings: { send: 0, wait: 0, receive: 0 }, _webSocketMessages: undefined };
      e._t0 = p.timestamp; e._wall = p.wallTime * 1000;
      e.request = { method: r.method, url: r.url, httpVersion: "", headers: headersOf(r.headers), queryString: [], cookies: [], headersSize: -1, bodySize: r.postData ? r.postData.length : 0, ...(r.postData ? { postData: { mimeType: r.headers?.["Content-Type"] || r.headers?.["content-type"] || "", text: r.postData } } : {}) };
      if (p.redirectResponse && e.response == null) { /* keep the newest request */ }
      entries.set(p.requestId, e);
      break;
    }
    case "Network.responseReceived": {
      const e = entries.get(p.requestId); if (!e) break;
      const r = p.response;
      e.response = { status: r.status, statusText: r.statusText, httpVersion: r.protocol || "", headers: headersOf(r.headers), cookies: [], content: { size: 0, mimeType: r.mimeType || "" }, redirectURL: r.headers?.location || "", headersSize: -1, bodySize: -1 };
      e._mime = r.mimeType || "";
      break;
    }
    case "Network.loadingFinished": {
      const e = entries.get(p.requestId); if (!e) break;
      entries.delete(p.requestId);
      e.time = Math.max(0, (p.timestamp - e._t0) * 1000);
      if (!e.response) e.response = { status: 0, statusText: "", httpVersion: "", headers: [], cookies: [], content: { size: 0, mimeType: "" }, redirectURL: "", headersSize: -1, bodySize: -1 };
      e.response.content.size = p.encodedDataLength || 0;
      const skip = /^(image|video|audio|font)\//.test(e._mime) || (p.encodedDataLength || 0) > MAX_BODY;
      const done = () => { delete e._t0; delete e._wall; delete e._mime; finished.push(e); };
      if (skip) { done(); break; }
      send("Network.getResponseBody", { requestId: p.requestId }, e._sessionId).then((res) => {
        if (res && res.result) { e.response.content.text = res.result.body; if (res.result.base64Encoded) e.response.content.encoding = "base64"; }
        done();
      });
      break;
    }
    case "Network.loadingFailed": {
      const e = entries.get(p.requestId); if (!e) break;
      entries.delete(p.requestId);
      e.time = Math.max(0, (p.timestamp - e._t0) * 1000);
      e.response = e.response || { status: 0, statusText: p.errorText || "failed", httpVersion: "", headers: [], cookies: [], content: { size: 0, mimeType: "" }, redirectURL: "", headersSize: -1, bodySize: -1 };
      delete e._t0; delete e._wall; delete e._mime; finished.push(e);
      break;
    }
    case "Network.webSocketCreated": {
      const e = { _requestId: p.requestId, _sessionId: sessionId, _resourceType: "websocket", pageref: null, startedDateTime: new Date().toISOString(), time: 0, request: { method: "GET", url: p.url, httpVersion: "", headers: [], queryString: [], cookies: [], headersSize: -1, bodySize: 0 }, response: { status: 101, statusText: "Switching Protocols", httpVersion: "", headers: [], cookies: [], content: { size: 0, mimeType: "x-unknown" }, redirectURL: "", headersSize: -1, bodySize: -1 }, cache: {}, timings: { send: 0, wait: 0, receive: 0 }, _webSocketMessages: [] };
      entries.set(p.requestId, e);
      finished.push(e); // listed as soon as it opens; frames keep landing on it
      break;
    }
    case "Network.webSocketHandshakeResponseReceived": {
      const e = entries.get(p.requestId); if (!e) break;
      e.response.status = p.response.status; e.response.statusText = p.response.statusText; e.response.headers = headersOf(p.response.headers);
      if (p.response.requestHeaders) e.request.headers = headersOf(p.response.requestHeaders);
      break;
    }
    case "Network.webSocketFrameSent":
    case "Network.webSocketFrameReceived": {
      const e = entries.get(p.requestId); if (!e) break;
      e._webSocketMessages.push({ type: method.endsWith("Sent") ? "send" : "receive", time: Date.now() / 1000, opcode: p.response.opcode, data: p.response.payloadData });
      break;
    }
    case "Network.webSocketClosed": {
      entries.delete(p.requestId);
      break;
    }
  }
}

function har() {
  return { log: { version: "1.2", creator: { name: "teams-har-record", version: "1" }, pages: [...pages.values()].map((pg) => ({ startedDateTime: pg.startedDateTime, id: pg.id, title: pg.title, pageTimings: {} })), entries: finished.map((e) => { const { _requestId, _sessionId, ...rest } = e; return rest; }) } };
}
function flush() {
  const tmp = out + ".tmp";
  const { entries, ...log } = har().log;
  // An entry at a time: a long capture is more than one string can hold.
  const file = fs.openSync(tmp, "w");
  try {
    fs.appendFileSync(file, `{"log":${JSON.stringify(log).slice(0, -1)},"entries":[`);
    entries.forEach((entry, i) => fs.appendFileSync(file, (i ? "," : "") + JSON.stringify(entry)));
    fs.appendFileSync(file, "]}}");
  } finally { fs.closeSync(file); }
  fs.renameSync(tmp, out);
}

const version = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json();
ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); return; }
  if (msg.method) onEvent(msg.method, msg.params, msg.sessionId);
};
await send("Target.setDiscoverTargets", { discover: true });
await send("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: false, flatten: true });
// Targets that existed before we attached.
const targets = await send("Target.getTargets");
for (const t of targets.result?.targetInfos || []) {
  if (["page", "service_worker", "shared_worker"].includes(t.type)) send("Target.attachToTarget", { targetId: t.targetId, flatten: true });
}
fs.mkdirSync(path.dirname(out), { recursive: true });
console.error(`recording to ${out}`);
const timer = setInterval(flush, 60_000);
let closing = false;
async function finish(why) {
  if (closing) return; closing = true;
  clearInterval(timer);
  // Bodies still being fetched get a moment.
  await new Promise((r) => setTimeout(r, 1500));
  flush();
  console.error(`wrote ${out} (${finished.length} entries, ${why})`);
  process.exit(0);
}
process.on("SIGTERM", () => finish("SIGTERM"));
process.on("SIGINT", () => finish("SIGINT"));
ws.onclose = () => finish("the app closed");
