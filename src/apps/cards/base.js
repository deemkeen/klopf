"use strict";
// What every card shares: JSON-RPC with the app that shows it (MCP Apps, 2026-01-26), and the
// look of that app. Text from other people goes into the page as text only.
const $ = id => document.getElementById(id);
const show = (el, on) => { el.hidden = !on; };
const el = (tag, cls, text) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
};

let host = {}, context = {};
const waiting = new Map();
let calls = 0;
const post = m => window.parent.postMessage({ jsonrpc: "2.0", ...m }, "*");
const ask = (method, params) => new Promise((ok, no) => {
  waiting.set(++calls, { ok, no });
  post({ id: calls, method, params });
});

/// What a tool said, as JSON. Throws what it refused with, marked as `refused`.
const said = r => {
  const text = r.content?.[0]?.text ?? "";
  if (r.isError) throw Object.assign(new Error(text || "That did not work."), { refused: true });
  try { return JSON.parse(text); } catch { throw new Error("This app did not hand the answer to the card."); }
};
const tool = async (name, args) => said(await ask("tools/call", { name, arguments: args }));

function say(what, bad) { $("say").textContent = what; $("say").classList.toggle("bad", !!bad); }

let busy = false;
/// Runs one thing at a time. Its button is off meanwhile and keeps the focus afterwards.
async function work(button, run) {
  if (busy) return;
  busy = true;
  button.setAttribute("aria-disabled", "true");
  try { await run(); } catch (e) { say(e.message, true); }
  button.removeAttribute("aria-disabled");
  busy = false;
}

function look(c) {
  context = { ...context, ...c };
  const root = document.documentElement;
  if (c.theme) root.style.colorScheme = c.theme === "dark" ? "dark" : "light";
  for (const [k, v] of Object.entries(c.styles?.variables ?? {})) {
    if (k.startsWith("--") && typeof v === "string") root.style.setProperty(k, v);
  }
  try { new Intl.DateTimeFormat(context.locale, { timeZone: context.timeZone }); } catch { context.locale = context.timeZone = undefined; }
  const s = c.safeAreaInsets;
  if (s) document.body.style.padding = ["top", "right", "bottom", "left"].map(k => `${Number(s[k]) || 0}px`).join(" ");
}

// Pieces of a file that travel at the same time. Klopf takes four calls of an app at once.
const AT_ONCE = 3;
/// Runs `one` for each of `list`, a few at a time.
const each = (list, one) => Promise.all(Array.from({ length: AT_ONCE }, async () => {
  for (let x; (x = list.shift()) !== undefined;) await one(x);
}));

function size(n) {
  const f = (v, unit) => `${new Intl.NumberFormat(context.locale, { maximumFractionDigits: 1 }).format(v)} ${unit}`;
  return n < 1024 ? f(n, "bytes") : n < 1048576 ? f(n / 1024, "KB") : f(n / 1048576, "MB");
}

const named = path => path.split("/").pop();
const NOT_YET = { needs_approval: "The other person has to allow this file.", working: "It is on its way." };

/// A whole file in Base64, in pieces. Without `fetch` Klopf gets it from the other person first.
async function bring({ from, share, path, fetch }, tell) {
  const at = (offset, id) => tool("klopf_file_part", { from, share, path, offset, ...(id ? { fetch: id } : {}) });
  const one = await at(0, fetch);
  if (one.state !== "done") throw new Error(`${NOT_YET[one.state] ?? "It is not here yet."} Try again later.`);
  const parts = [one.data], left = [];
  for (let o = one.bytes; one.bytes > 0 && o < one.size; o += one.bytes) left.push(o);
  let here = one.bytes;
  tell(here / (one.size || 1));
  await each(left, async o => {
    const v = await at(o, one.fetch);
    parts[o / one.bytes] = v.data;
    here += v.bytes;
    tell(here / one.size);
  });
  return { mimeType: one.mimeType, data: parts.join("") };
}
const coming = part => say(`Getting it from your computer: ${Math.round(100 * part)} %`);
/// Hands a file to the app, which asks the person where to save it.
async function save(name, { mimeType, data }) {
  say("Your app asks you now.");
  const r = await ask("ui/download-file", { contents: [{ type: "resource", resource: { uri: `file:///${name}`, mimeType, blob: data } }] });
  r.isError ? say("It was not saved. You can try again.", true) : say("Handed to your app to save.");
}

/// Begins the card. `on.input` gets what the tool was called with, `on.result` its answer.
function begin(name, on) {
  window.addEventListener("message", e => {
    const m = e.data;
    if (e.source !== window.parent || m?.jsonrpc !== "2.0") return;
    if (m.method === undefined) {
      const w = waiting.get(m.id);
      waiting.delete(m.id);
      if (w) m.error ? w.no(new Error(m.error.message)) : w.ok(m.result ?? {});
      return;
    }
    const p = m.params ?? {};
    if (m.id !== undefined) {
      const known = ["ping", "ui/resource-teardown"].includes(m.method);
      return post(known ? { id: m.id, result: {} } : { id: m.id, error: { code: -32601, message: "Method not found" } });
    }
    if (m.method === "ui/notifications/tool-input") on.input(p.arguments ?? {});
    if (m.method === "ui/notifications/tool-result") Promise.resolve(on.result(p)).catch(e => say(e.message, true));
    if (m.method === "ui/notifications/tool-cancelled") say("The app stopped before the answer was here.");
    if (m.method === "ui/notifications/host-context-changed") look(p);
  });
  ask("ui/initialize", {
    protocolVersion: "2026-01-26",
    appInfo: { name, version: "1" },
    appCapabilities: { availableDisplayModes: ["inline"] },
  }).then(r => {
    host = r.hostCapabilities ?? {};
    look(r.hostContext ?? {});
    post({ method: "ui/notifications/initialized", params: {} });
    const tell = () => {
      const b = document.body.getBoundingClientRect();
      post({ method: "ui/notifications/size-changed", params: { width: Math.ceil(b.width), height: Math.ceil(b.height) } });
    };
    new ResizeObserver(tell).observe(document.body);
    tell();
  }, e => say(e.message, true));
}
