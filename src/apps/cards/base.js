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
const icon = name => $("icons").content.querySelector(`[data-i="${name}"]`).cloneNode(true);
/// A sign in front of a name: an icon, or with `round` the first letter of a person's name.
function sign(what, cls = "") {
  const s = el("span", `sign ${cls}`);
  s.setAttribute("aria-hidden", "true");
  s.append(cls === "round" ? (Array.from(what.trim())[0] ?? "").toUpperCase() : icon(what));
  return s;
}
/// A row of a list. With `open` one can press it.
function row(mark, name, more, open) {
  const li = el("li"), b = el(open ? "button" : "div", "row");
  b.append(mark, el("b", "", name));
  if (more.length) { const m = el("span", "more"); m.append(...more); b.append(m); }
  if (open) {
    const go = icon("next");
    go.classList.add("go");
    b.append(go);
    b.type = "button";
    b.onclick = () => work(b, open);
  }
  li.append(b);
  return li;
}
/// The button above the heading that leads up, and where to.
function up(label, run) {
  const b = $("up");
  show(b, !!label);
  if (!label) return;
  b.replaceChildren(icon("back"), el("span", "", label));
  b.onclick = run;
}
/// A long text: its first lines, and a button for the rest. A card does not scroll inside.
function clip(pre, button, text, lines = 12, most = 1200) {
  const short = text.split("\n").slice(0, lines).join("\n").slice(0, most);
  pre.textContent = short;
  show(pre, text !== "");
  show(button, short.length < text.length);
  pre.tabIndex = -1;
  button.onclick = () => { pre.textContent = text; show(button, false); pre.focus(); };
}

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
  // The type of the app. The rules of the frame let it come from Claude alone.
  if (typeof c.styles?.css?.fonts === "string") $("fonts").textContent = c.styles.css.fonts;
  const s = c.safeAreaInsets;
  if (s) document.body.style.padding = ["top", "right", "bottom", "left"].map(k => `${Number(s[k]) || 0}px`).join(" ");
}

/// How many rows of `high` pixels to show at first: as many as the app has room for, three to eight.
function room(high) {
  const most = Number(context.containerDimensions?.maxHeight);
  return most > 0 ? Math.min(8, Math.max(3, Math.floor((most - 170) / high))) : 8;
}
const on = (t, how) => {
  const d = new Date(t);
  return isNaN(d) ? "" : d.toLocaleString(context.locale, { timeZone: context.timeZone, ...how });
};
function when(t) {
  const time = { hour: "2-digit", minute: "2-digit" }, day = { day: "numeric", month: "short" }, key = { dateStyle: "short" };
  return on(t, on(t, key) === on(Date.now(), key) ? time : { ...day, ...time });
}
const date = t => on(t, { day: "numeric", month: "long", year: "numeric" });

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

// What the other side says became of a delivered message, by the name of its agent.
const PROGRESS = {
  working: [a => `${a} is working on it.`, ["clock", "warn"]],
  finished: [a => `${a} has finished. No answer has come.`, ["clock", "warn"]],
  stopped: [a => `${a} stopped before it was done.`, ["no", "bad"]],
};
const waits = v => ["held", "queued", "waiting", "answer_held"].includes(v.state) || v.progress === "working";
// What waits is looked after this often, and for as long as a call can still run.
const EVERY = 5000, LONGEST = 16 * 60000;
/// Gives `put` a status, and each later one while it waits. Returns what ends that.
function follow(first, put) {
  let timer, over = false;
  const began = Date.now();
  const later = id => {
    timer = setTimeout(async () => {
      if (over || Date.now() - began > LONGEST) return;
      if (document.hidden) return later(id);
      try {
        const n = await tool("klopf_status", { id });
        if (over) return;
        put(n);
        if (waits(n)) later(id);
      } catch { later(id); }
    }, EVERY);
  };
  put(first);
  if (waits(first) && host.serverTools) later(first.id);
  return () => { over = true; clearTimeout(timer); };
}

/// Begins the card. `on.input` gets what the tool was called with, `on.result` its answer.
function begin(name, on) {
  const bones = el("div", "bones"), main = document.querySelector("main");
  bones.append(el("i"), el("i"), el("i"));
  main.insertBefore(bones, main.lastElementChild);
  const fail = why => { bones.remove(); say(why, true); };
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
    if (m.method === "ui/notifications/tool-result") { bones.remove(); (async () => on.result(p))().catch(e => fail(e.message)); }
    if (m.method === "ui/notifications/tool-cancelled") fail("The app stopped before the answer was here.");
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
  }, e => fail(e.message));
}
