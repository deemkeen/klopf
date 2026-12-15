// A real Chrome without a window, driven over its own debugging protocol. Nothing to
// install: Node 22 or newer has fetch and WebSocket. Only the tests use this; none of it is
// in Klopf.
import { spawn } from 'node:child_process';
import { mkdtempSync, rmSync, existsSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const PLACES = [
  process.env.KLOPF_CHROME,
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/Applications/Chromium.app/Contents/MacOS/Chromium',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
  '/usr/bin/chromium-browser',
];

export const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

export async function open(look) {
  const chrome = PLACES.find((p) => p && existsSync(p));
  if (!chrome) throw new Error('no Chrome found; KLOPF_CHROME names one');
  const dir = mkdtempSync(join(tmpdir(), 'klopf-browser-'));
  const child = spawn(
    chrome,
    [
      '--headless=new', '--remote-debugging-port=0', `--user-data-dir=${dir}`, '--no-first-run',
      '--no-default-browser-check', '--disable-background-networking', '--disable-component-update',
      '--disable-sync', '--disable-extensions', '--mute-audio', '--disable-gpu',
      // Only this computer: no page asks anybody else.
      '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost, EXCLUDE klopf.localhost',
      ...(process.env.CI ? ['--no-sandbox'] : []),
      'about:blank',
    ],
    { stdio: ['ignore', 'ignore', 'pipe'] },
  );
  const address = await new Promise((found, lost) => {
    let said = '';
    child.stderr.on('data', (d) => {
      said += d;
      const m = said.match(/ws:\/\/\S+/);
      if (m) found(m[0]);
    });
    child.on('exit', () => lost(new Error('Chrome did not start: ' + said.slice(-400))));
    setTimeout(() => lost(new Error('Chrome did not start in time')), 30000).unref();
  });
  const host = new URL(address).host;
  const tabs = await (await fetch(`http://${host}/json`)).json();
  const tab = new Tab(tabs.find((t) => t.type === 'page').webSocketDebuggerUrl, look);
  await tab.ready();
  tab.close = async () => {
    const gone = new Promise((r) => child.on('exit', r));
    child.kill();
    await gone;
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  };
  return tab;
}

class Tab {
  errors = [];
  #answers = new Map();
  #events = new Map();
  #n = 0;

  constructor(address, look) {
    this.look = look;
    this.ws = new WebSocket(address);
    this.ws.onmessage = ({ data }) => {
      const m = JSON.parse(data);
      if (m.id) {
        const [ok, no] = this.#answers.get(m.id);
        this.#answers.delete(m.id);
        return m.error ? no(new Error(m.error.message)) : ok(m.result);
      }
      if (m.method === 'Runtime.exceptionThrown') {
        const x = m.params.exceptionDetails;
        this.errors.push(x.exception?.description || x.text);
      }
      if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error')
        this.errors.push(m.params.args.map((a) => a.value ?? a.description).join(' '));
      if (m.method === 'Log.entryAdded' && m.params.entry.level === 'error')
        this.errors.push(`${m.params.entry.text} ${m.params.entry.url || ''}`);
      for (const f of this.#events.get(m.method) || []) f(m.params);
      this.#events.delete(m.method);
    };
  }

  send(method, params = {}) {
    const id = ++this.#n;
    return new Promise((ok, no) => {
      this.#answers.set(id, [ok, no]);
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  once(method) {
    return new Promise((r) => this.#events.set(method, [...(this.#events.get(method) || []), r]));
  }

  async ready() {
    await new Promise((r) => (this.ws.onopen = r));
    const { width, height, dark, script } = this.look;
    for (const on of ['Page', 'Runtime', 'Log']) await this.send(on + '.enable');
    await this.send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 768 });
    await this.send('Emulation.setEmulatedMedia', {
      features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }],
    });
    if (!script) await this.send('Emulation.setScriptExecutionDisabled', { value: true });
  }

  async go(url) {
    const loaded = this.once('Page.loadEventFired');
    await this.send('Page.navigate', { url });
    await loaded;
  }

  async reload() {
    const loaded = this.once('Page.loadEventFired');
    await this.send('Page.reload');
    await loaded;
  }

  /// Runs `f` in the page with `args`, and returns what it returns.
  async run(f, ...args) {
    const r = await this.send('Runtime.evaluate', {
      expression: `(${f})(...${JSON.stringify(args)})`,
      returnByValue: true,
      awaitPromise: true,
    });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
    return r.result.value;
  }

  /// Waits until `f` returns something true, and returns it.
  async until(what, f, ...args) {
    const end = Date.now() + 15000;
    for (;;) {
      let got;
      try {
        got = await this.run(f, ...args);
      } catch (e) {
        // The page is just being replaced.
        if (Date.now() > end) throw e;
      }
      if (got) return got;
      if (Date.now() > end) throw new Error(`waited for ${what}, and it never came; the page:\n${await this.text()}`);
      await sleep(25);
    }
  }

  text() {
    return this.run(() => document.getElementById('main')?.innerText || document.body.innerText);
  }

  /// The place of the first visible element of `css` whose words hold `label`, scrolled to
  /// only where it is out of sight.
  place(css, label = '') {
    return this.until(`${css} ${label}`, (css, label) => {
      const seen = (x) => x.checkVisibility({ visibilityProperty: true }) && x.getBoundingClientRect().width > 0;
      const el = [...document.querySelectorAll(css)].find((x) => seen(x) && (x.innerText || x.value || '').includes(label));
      if (!el || el.disabled) return null;
      let r = el.getBoundingClientRect();
      if (r.top < 0 || r.bottom > innerHeight) {
        el.scrollIntoView({ block: 'center' });
        r = el.getBoundingClientRect();
      }
      const at = { x: r.left + r.width / 2, y: r.top + r.height / 2 };
      // Nothing lies over it.
      const top = document.elementFromPoint(at.x, at.y);
      return top && (el.contains(top) || top.contains(el) || top.closest('label')?.control === el) ? at : null;
    }, css, label);
  }

  async click(css, label) {
    // Chrome drops a click on a page it has not drawn yet, and a person sees none of it: the
    // place counts once the page is loaded, drawn, and the thing stays where it is.
    let at, before;
    do {
      before = at;
      await this.until('the page to be drawn', () => document.readyState === 'complete');
      await this.send('Page.captureScreenshot', { format: 'jpeg', quality: 1 });
      at = await this.place(css, label);
    } while (before?.x !== at.x || before?.y !== at.y);
    for (const type of ['mousePressed', 'mouseReleased'])
      await this.send('Input.dispatchMouseEvent', { type, ...at, button: 'left', clickCount: 1 });
  }

  type(text) {
    return this.send('Input.insertText', { text });
  }

  async key(key, shift = false) {
    const code = { Tab: 9, Enter: 13, ' ': 32 }[key];
    const text = key === 'Enter' ? '\r' : key === ' ' ? ' ' : undefined;
    const all = { key, code: key === ' ' ? 'Space' : key, windowsVirtualKeyCode: code, modifiers: shift ? 8 : 0 };
    await this.send('Input.dispatchKeyEvent', { type: 'keyDown', ...all, text });
    await this.send('Input.dispatchKeyEvent', { type: 'keyUp', ...all });
  }

  async picture(path) {
    const { data } = await this.send('Page.captureScreenshot', { format: 'png' });
    writeFileSync(path, Buffer.from(data, 'base64'));
  }
}
