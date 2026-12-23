// The flows of ../browser.rs. Each plays what a person does, with the mouse or the keyboard,
// and checks what they see.
import { createInterface } from 'node:readline';
import { open, sleep } from './chrome.mjs';

const { flow, look, url, more } = JSON.parse(process.env.KLOPF_SCENE);
const answers = createInterface({ input: process.stdin })[Symbol.asyncIterator]();

/// Asks the test for what another person does.
async function hand(what) {
  console.log('hand: ' + what);
  return JSON.parse((await answers.next()).value);
}

function check(is, what, seen) {
  if (!is) throw new Error(what + (seen === undefined ? '' : `: ${JSON.stringify(seen)}`));
}

const tab = await open(look);

// ---------- what the flows share ----------

const value = (css) => tab.run((css) => document.querySelector(css)?.value ?? null, css);
const has = (words) => tab.until(`"${words}"`, (w) => document.getElementById('main')?.innerText.includes(w), words);
const shows = async (words) => (await tab.text()).includes(words);

/// How many questions the conversation holds.
const asked = () => tab.run(() => document.querySelectorAll('#main .bubble--you').length);

/// Types into the field of the start page, sends with Enter, and waits for the answer.
async function ask(words) {
  await tab.click('#ask-text');
  await tab.type(words);
  await tab.key('Enter');
  await answered(words);
}

const answered = (words) =>
  tab.until(`the answer to "${words}"`, (w) => document.getElementById('last')?.innerText.includes(w), words);

/// Where the last question stands in the window, and what lies at its place.
const last = () =>
  tab.run(() => {
    const r = document.getElementById('last').getBoundingClientRect();
    return { top: r.top, height: innerHeight, width: document.documentElement.scrollWidth, window: innerWidth };
  });

/// The answer is what one sees: its question stands in the upper half, and nothing runs out
/// of the window sideways.
async function answerInSight() {
  const at = await last();
  check(at.top >= -1 && at.top < at.height / 2, 'the answer is not in sight', at);
  check(at.width <= at.window, 'the page is wider than the window', at);
}

/// The field for the next question takes a click and the words.
async function fieldReachable() {
  await tab.click('#ask-text');
  check(await tab.run(() => document.activeElement?.id === 'ask-text'), 'the field takes no focus');
}

const card = () =>
  tab.run(() => {
    let text = '';
    for (let x = document.getElementById('last'); x; x = x.nextElementSibling) text += x.innerText + '\n';
    return text;
  });

// ---------- the flows ----------

const flows = {
  async setup() {
    await tab.go(url + '/');
    await has(more.name);
    await tab.click('input[name="name"]');
    await tab.type('Anna');
    await tab.key('Enter');
    await has(more.device);
    await tab.click('input[name="device_label"]');
    await tab.run(() => document.querySelector('input[name="device_label"]').select());
    await tab.type('Office Mac');
    await tab.key('Enter');
    await has(more.first);
    // It waits over a reload, until it is answered.
    await tab.reload();
    await has(more.first);
    await tab.click(`button[name="goal"][value="${more.goal}"]`);
    await tab.until('the choice to be taken', (goal) => !document.querySelector(`button[name="goal"][value="${goal}"]`), more.goal);
    if (more.goal === 'share') await has(more.link);
    await tab.reload();
    check(!(await shows(more.first)), 'the first question comes back');
    check(!(await shows(more.name)) && !(await shows(more.device)), 'the setup comes back');
    // Somebody to share with comes first: that stays, with the way to it.
    if (more.goal === 'share') await has(more.link);
    await fieldReachable();
    await answerOrPageFits();
  },

  async question() {
    await tab.go(url + '/');
    await ask('Welche Ordner teilt Ben mit mir?');
    check((await card()).includes('berichte'), 'no card with the folder', await card());
    if (look.script) {
      await answerInSight();
      const focus = await tab.run(() => document.activeElement !== document.body && !!document.activeElement.closest('#main'));
      check(focus, 'the focus is lost');
    }
    await ask('Und was darf er hier?');
    check((await asked()) === 2, 'the question before is gone');
    await (look.script ? answerInSight() : null);
    await fieldReachable();
    // A full view from the card, and back to the conversation.
    const link = '#main a[href*="from=chat"]';
    await tab.click(link);
    await tab.until('the full view', () => location.pathname !== '/' || location.search !== '');
    await tab.click('a', more.back);
    await answered('Und was darf er hier?');
    check((await asked()) === 2, 'the conversation is not as it was');
    await answerOrPageFits();
  },

  async decisions() {
    const waits = () => tab.run(() => document.querySelector('.askbox__waits')?.innerText || '');
    await tab.go(url + '/');
    await tab.click('button', more.open);
    await tab.click('button', more.pin);
    const pin = await tab.until('the PIN', () => document.querySelector('.pin-digits')?.innerText);
    check(await shows(more.whose), 'the PIN does not say whose it is');
    await hand('Ben');
    await tab.until('the first decision', () => document.querySelector('#waiting')?.innerText.includes('Ben'));
    await ask('Wer sind meine Kontakte?');
    await answerInSight();
    check((await waits()).startsWith('1 '), 'the field does not name what waits', await waits());
    const digits = () => tab.run(() => document.querySelector('.pin-digits')?.innerText);
    check((await digits()) === pin, 'what is shown once is gone after the question');
    const before = (await last()).top;
    await hand('Dmitri');
    await tab.until('the second decision', () => document.querySelector('.askbox__waits')?.innerText.startsWith('2 '));
    const after = (await last()).top;
    check(Math.abs(after - before) <= 24, 'the answer jumped', { before, after });
    await answerInSight();
    check((await digits()) === pin, 'what is shown once is gone after the knock');
    // From the field to what waits, and its buttons.
    await tab.click('.askbox__waits a');
    const inSight = () => {
      const r = document.getElementById('waiting').getBoundingClientRect();
      return r.top >= -1 && r.top < innerHeight;
    };
    await tab.until('what waits, in sight', inSight);
    await tab.click('#waiting button', more.notNow);
    // Two knocks of one second stand in either order.
    await tab.until('one decision less', () => {
      const text = document.getElementById('waiting').innerText;
      return text.includes('Ben') !== text.includes('Dmitri');
    });
    check((await digits()) === pin, 'what is shown once is gone after a decision');
    await answerOrPageFits();
  },

  async note() {
    const there = `${url}/contacts/${more.ben}`;
    const words = 'Kannst du dir den Plan ansehen?';
    const state = () =>
      tab.run(() => ({
        text: document.getElementById('note-text').value,
        to: document.getElementById('note-to').value,
        file: document.querySelector('.modes__pane--write input[name="file"]')?.value,
      }));
    const same = (a, b, what) => check(JSON.stringify(a) === JSON.stringify(b), what, { a, b });
    const mode = (id) => tab.click(`label[for="${id}"]`);
    await tab.go(`${there}?attach=plans/house.pdf&to=diary`);
    await mode('mode-write');
    await tab.click('#note-text');
    await tab.type(words);
    const before = await state();
    same(before, { text: words, to: 'diary', file: 'plans/house.pdf' }, 'the note is not begun as it should');
    // Klopf is asked, in its own field.
    await mode('mode-klopf');
    await tab.click('#aside-text');
    await tab.type('Was darf Ben hier?');
    await tab.key('Enter');
    await has('Was darf Ben hier?');
    await tab.until('the empty field for Klopf', () => document.getElementById('aside-text')?.value === '');
    same(await hand('notes'), [], 'the private question went to Ben');
    await mode('mode-write');
    same(await state(), before, 'the note changed while Klopf was asked');

    // The other way round: a question begun, and the note sent.
    await mode('mode-klopf');
    await tab.click('#aside-text');
    await tab.type('Welche Ordner');
    await mode('mode-write');
    await tab.click('.modes__pane--write button.pill--primary');
    await tab.until('the note to be sent', () => document.getElementById('note-text')?.value === '');
    const notes = await hand('notes');
    check(notes.length === 1 && notes[0].includes(words) && notes[0].includes('diary'), 'not the one note for diary', notes);
    check(!notes[0].includes('Welche Ordner'), 'the question went along');
    await mode('mode-klopf');
    check((await value('#aside-text')) === 'Welche Ordner', 'the question begun is gone', await value('#aside-text'));
    await answerOrPageFits();
  },

  async tool() {
    await tab.go(url + '/');
    await ask('Erstelle ein neues Tool für Anna');
    // Written by the stand-in, so that there is a draft.
    const field = '#main textarea[name="words"], #main input[name="words"]';
    await tab.click(field);
    await tab.type('Zeig die Docker-Container');
    await tab.click('button[value="write:claude"]');
    await has(more.thing);
    const draft = await hand('draft');
    check(draft.anna && !draft.ben && draft.starts === 1, 'no draft for Anna', draft);

    await ask('Welche Dateien teilt Ben?');
    check((await card()).includes('berichte'), 'no card with the files of Ben', await card());
    // A second one asks which to go on with, and moves nothing.
    await ask('Erstelle ein neues Tool für Ben');
    const asks = await card();
    check(asks.includes('Anna') && asks.includes('Ben') && !asks.includes(more.thing), 'a second tool does not ask', asks);
    await ask('Welche Dateien teilt Ben?');
    await tab.click('button', more.goOn);
    await tab.until('the tool for Anna', (thing) => {
      let text = '';
      for (let x = document.getElementById('last'); x; x = x.nextElementSibling) text += x.innerText;
      return text.includes(thing) && text.includes('Anna');
    }, more.thing);
    const now = await hand('draft');
    check(JSON.stringify(now) === JSON.stringify(draft), 'the draft moved', { draft, now });
    await answerOrPageFits();
  },

  async slow() {
    const reading = () => tab.until('the program to read', (w) => document.getElementById('main').innerText.includes(w), more.reading);
    const done = () => tab.until('the end of reading', (w) => !document.getElementById('main').innerText.includes(w), more.reading);
    await tab.go(url + '/');
    await tab.click('.askbox__leads summary');
    await tab.click('button', more.lead);
    await tab.until('the program to lead', () => document.querySelector('.askbox__hint--led'));
    // Typed on while it reads: the answer to the sentence before changes nothing.
    await ask('wer ist hier eigentlich alles dabei');
    await reading();
    await hand('quick');
    await ask('und was wartet auf mich');
    await done();
    const now = await card();
    await sleep(3500);
    check((await asked()) === 2 && (await card()) === now, 'an answer of before changed the last card', await card());
    // Stopped: Klopf's rules answer, and nothing keeps turning.
    await hand('slow');
    await ask('Wer sind meine Kontakte?');
    await reading();
    await tab.click('button', more.stop);
    await done();
    const end = await card();
    check(end.includes(more.stopped) && end.includes('Ben'), 'the rules did not answer', end);
    check(await tab.run(() => !document.querySelector('[data-secs]')), 'something still counts');
    await fieldReachable();
    await answerOrPageFits();
  },

  async keyboard() {
    await tab.go(url + '/');
    // Goes on with Tab until `f` holds for what has the focus; everything on the way is seen.
    const tabTo = async (what, f, ...args) => {
      for (let n = 0; n < 200; n++) {
        await tab.key('Tab');
        const at = await tab.run(() => {
          const a = document.activeElement;
          if (!a || a === document.body) return null;
          const r = a.getBoundingClientRect();
          // A choice draws its focus on its label.
          const shown = a.matches('.visually-hidden, .modes__radio') ? a.nextElementSibling : a;
          const s = getComputedStyle(shown);
          return {
            what: a.outerHTML.slice(0, 160), top: r.top, bottom: r.bottom, window: innerHeight,
            ring: s.outlineStyle !== 'none' && parseFloat(s.outlineWidth) >= 2, wide: document.documentElement.scrollWidth - innerWidth,
          };
        });
        if (!at) continue;
        check(at.ring, 'the focus is not seen', at);
        check(at.bottom > 0 && at.top < at.window, 'the focus is out of sight', at);
        check(at.wide <= 0, 'the page is wider than the window', at);
        if (await tab.run(f, ...args)) return;
      }
      throw new Error(`Tab does not reach ${what}`);
    };
    const atField = () => document.activeElement.id === 'ask-text';
    await tabTo('the field', atField);
    await tab.type('Welche Dateien teilt Ben?');
    await tab.key('Enter');
    await answered('Welche Dateien teilt Ben?');
    await answerInSight();
    await tabTo('"Open" of the folder', () => document.activeElement.matches('#main .folder button'));
    await tab.key('Enter');
    await has('nummer-12.pdf');
    await answerInSight();
    const tall = await tab.run(() => document.documentElement.scrollHeight - document.getElementById('last').offsetTop > innerHeight);
    check(tall, 'the card is not longer than the window');
    // From the long card on to the field below, and to the decision above.
    await tabTo('the field below the card', atField);
    await tab.type('Wer sind meine Kontakte?');
    await tab.key('Enter');
    await answered('Wer sind meine Kontakte?');
    await tab.run(() => document.getElementById('waiting').scrollIntoView());
    await tabTo('the decision', (w) => document.activeElement.matches('#waiting button') && document.activeElement.innerText.includes(w), more.open);
    await tab.key('Enter');
    await has(more.opened);
    await answerOrPageFits();
  },

  async ended() {
    await tab.go(url + '/');
    await ask('Welche Dateien teilt Ben?');
    await tab.click('#main .folder button', 'berichte');
    await has('november.csv');
    await ask('Wer sind meine Kontakte?');
    await hand('end');
    // Both cards from before show the state of now, and nothing is fetched by itself.
    const again = () => tab.run(() => [...document.querySelectorAll('#main details')].filter((d) => !d.open).map((d) => d.querySelector('summary').innerText));
    const folds = await again();
    check(folds.length >= 2, 'the cards of before are not folded', folds);
    for (const n of [0, 0]) {
      const before = await asked();
      await tab.run((n) => [...document.querySelectorAll('#main details:not([open])')].filter((d) => d.querySelector('form'))[n]?.querySelector('summary').click(), n);
      await tab.click('#main details[open] form button');
      await tab.until('the card of now', (n) => document.querySelectorAll('#main .bubble--you').length > n, before);
      const now = await card();
      check(!now.includes('november.csv') && !(await tab.run(() => !!document.querySelector('#last ~ * button[name="get"]'))), 'the card shows what was', now);
    }
    check((await hand('fetches')) === 0, 'something was fetched');
    await answerOrPageFits();
  },

  async app() {
    await tab.go(url + '/apps');
    await tab.click('#add-app .switches label.check', 'Ben');
    await tab.click('#add-app button', more.connect);
    const key = () => tab.run(() => document.querySelector('#key-claude-app [data-copy^="klopf_app_"]')?.dataset.copy);
    await tab.until('the key', () => document.querySelector('#key-claude-app [data-copy^="klopf_app_"]'));
    const first = await key();
    const top = await tab.run(() => document.getElementById('app-claude-app').getBoundingClientRect().top);
    check(top > -20 && top < look.height / 2, 'the key is not in sight', top);
    check(!(await tab.text()).includes(first), 'the whole key is on the screen');
    // It stays while one changes something else, and when the first call comes in.
    await tab.click('#app-claude-app .switches label.check', 'Ben');
    await has(more.nobody);
    check((await key()) === first, 'the switch took the key away');
    await hand('call ' + first);
    await has(more.called);
    check((await key()) === first, 'the first call took the key away');
    await answerOrPageFits();
    await tab.reload();
    await has(more.called);
    check(!(await key()), 'a reload shows the key again');
  },

  async cards() {
    const inside = (f, ...a) => tab.run(`(...a) => { const $ = (c) => document.getElementById('card').contentDocument?.querySelector(c); return (${f})($, ...a); }`, ...a);
    const until = (what, f, ...a) => tab.until(what, `(...a) => { const d = document.getElementById('card').contentDocument; const $ = (c) => d?.querySelector(c); return (${f})($, ...a); }`, ...a);
    const text = () => inside(($) => $('main').innerText);
    const reads = async (words) => {
      await until(`"${words}" on the card`, ($, w) => $('main')?.innerText.includes(w), words).catch(async (e) => {
        throw new Error(`${e.message}\nthe card: ${await text()}`);
      });
    };
    /// A press where the thing is, as a finger does it.
    const press = async (css, label = '') => {
      const at = await until(`${css} ${label}`, ($, css, label) => {
        const d = $('body').ownerDocument;
        const e = [...d.querySelectorAll(css)].find((x) => x.checkVisibility() && x.innerText.includes(label));
        if (!e || e.hasAttribute('aria-disabled')) return null;
        // While the app still makes room for the card, things move.
        if (Math.abs(d.defaultView.innerHeight - d.body.getBoundingClientRect().height) > 1) return null;
        e.scrollIntoView({ block: 'nearest' });
        const outer = d.defaultView.frameElement;
        let r = e.getBoundingClientRect(), o = outer.getBoundingClientRect();
        if (o.top + r.bottom > innerHeight || o.top + r.top < 0) scrollBy(0, o.top + r.top - innerHeight / 2);
        r = e.getBoundingClientRect(); o = outer.getBoundingClientRect();
        const least = d.defaultView.matchMedia('(pointer: coarse)').matches ? 44 : 36;
        if (r.height < least && e.tagName === 'BUTTON') throw new Error(`${css} is only ${r.height} high`);
        return { x: o.left + r.left + r.width / 2, y: o.top + r.top + r.height / 2 };
      }, css, label);
      await sleep(80);
      for (const type of ['mousePressed', 'mouseReleased'])
        await tab.send('Input.dispatchMouseEvent', { type, ...at, button: 'left', clickCount: 1 });
    };
    if (look.width < 768) {
      await tab.send('Emulation.setTouchEmulationEnabled', { enabled: true });
      check(await tab.run(() => matchMedia('(pointer: coarse)').matches), 'this is no touch screen');
    }
    const open = async (tool, args = {}, how = {}) => {
      await tab.go('about:blank');
      await tab.go(`${more.chat}/#${encodeURIComponent(JSON.stringify({ tool, args, dark: look.dark, ...how }))}`);
    };
    const fits = async (what) => {
      // As the window is, as narrow as a card gets, and as a panel beside the chat.
      for (const width of [0, 296, 600]) {
        await tab.run((w) => { document.getElementById('card').style.width = w ? w + 'px' : ''; }, width);
        const wide = await until(`${what} at ${width}`, ($, w) => {
          const d = $('body').ownerDocument, view = d.defaultView;
          if (w && view.innerWidth !== w) return null;
          // Nothing stands out of the card, or scrolls inside it.
          const edge = d.documentElement.clientWidth;
          const out = [...d.querySelectorAll('main *')].filter((e) => e.checkVisibility() && !e.closest('svg') && e.getBoundingClientRect().right > edge + 0.5);
          return { by: d.documentElement.scrollWidth - view.innerWidth, out: out.map((e) => e.outerHTML.slice(0, 120)) };
        }, width);
        check(wide.by <= 0 && !wide.out.length, `${what} is too wide at ${width}`, wide);
        // The app learns the height from the card.
        await until(`all of ${what}`, ($) => $('body').getBoundingClientRect().height - $('body').ownerDocument.defaultView.innerHeight <= 1);
        if (process.env.KLOPF_PICTURES && (width === 0 || look.width > 768))
          await tab.picture(`${process.env.KLOPF_PICTURES}/card-${what.replaceAll(' ', '-')}-${look.name}${width ? `-${width}` : ''}.png`);
      }
      await tab.run(() => { document.getElementById('card').style.width = ''; });
      // Until it stands still again: what one presses next must not move.
      await until(`${what} as before`, ($) => {
        const d = $('body').ownerDocument, outer = d.defaultView.frameElement;
        return outer.clientWidth === outer.parentElement.clientWidth && Math.abs(d.defaultView.innerHeight - $('body').getBoundingClientRect().height) <= 1;
      });
      await sleep(60);
    };

    // Tools on Ben's computer.
    if (more.task) {
      await open('klopf_tools', { contact: 'ben' });
      await reads("What you may do on Ben's computer");
      await reads('Renew the certificate of ‹shop› for ‹days› days');
      await fits('the tools');
      const at = (name) => `#tools li:nth-child(${['domain', 'words', 'shop', 'logs'].indexOf(name) + 1})`;
      const result = (name, words) => until(`"${words}" at ${name}`, ($, css, w) => $(css)?.innerText.includes(w), at(name), words);
      await press(`${at('domain')} button`, 'Look');
      await result('domain', 'Give a value for domain.');
      await tab.type('shop.example');
      await press(`${at('domain')} button`, 'Look');
      await result('domain', 'shop.example 2027-03-01');
      await press(`${at('words')} textarea`);
      await tab.type('<img src=x onerror=alert(1)>');
      await press(`${at('words')} button`, 'Look');
      await result('words', 'Done.');
      check(await inside(($) => !$('#tools img') && $('#tools li:nth-child(2) pre').innerText === '<img src=x onerror=alert(1)>'), 'an output became HTML');
      // A change waits for Ben, and its result comes without a click.
      await press(`${at('shop')} button`, 'Run');
      await result('shop', 'Ben has to allow it');
      await fits('a tool that waits');
      await hand('allow');
      await result('shop', 'renewed bakery 30');
      await fits('a result');
      // What deletes asks once more.
      await press(`${at('logs')} button`, 'Run');
      await result('logs', 'This deletes something. Run it?');
      check((await tab.run(() => window.calls.filter((c) => c.name === 'klopf_run').length)) === 1, 'it ran without the second click');
      await press(`${at('logs')} button`, 'Yes, run it');
      await hand('decline');
      await result('logs', 'Ben said no.');
      // A tool Claude ran itself, and from there all of them.
      await open('klopf_look', { on: 'ben/diagnose', tool: 'cert_expiry', values: { domain: 'shop.example' } });
      await reads('domain: shop.example');
      await reads('shop.example 2027-03-01');
      await fits('a look of Claude');
      await press('#refresh', 'All tools there');
      await reads('Delete the old logs');
      await open('klopf_status', { id: await tab.run(() => JSON.parse(window.came).id) });
      await reads('shop.example 2027-03-01');
      await fits('a result looked after');
      await open('klopf_tools', { contact: 'ben' }, { bare: true });
      await reads('Delete the old logs');
      check(await inside(($) => !$('#tools button')), 'a button that does nothing');
      // Many tools: the first ones, and what one has written there stays.
      await open('klopf_tools', { contact: 'ben' });
      await reads('Delete the old logs');
      await tab.run(() => {
        const v = JSON.parse(window.came);
        v.tools = [...v.tools, ...v.tools];
        send({ method: 'ui/notifications/tool-result', params: { content: [{ type: 'text', text: JSON.stringify(v) }] } });
      });
      await reads('Show all 8 tools');
      await press('#tools input');
      await tab.type('shop.example');
      await press('#rest');
      await until('eight tools', ($) => $('#tools').children.length === 8 && $('#tools input').value === 'shop.example');
      await open('klopf_tools', { contact: 'dora' });
      await reads('There is no contact with that name');
      return;
    }

    // Contacts, and from there a conversation.
    await open('klopf_contacts');
    await reads('Agents: books');
    await fits('the contacts');
    await press('#people button', 'Ben');
    await reads('No messages yet.');
    await press('#words');
    await tab.type('Did the <b>bakery</b> write?');
    await press('#send');
    await reads('Did the <b>bakery</b> write?');
    await hand('answer');
    // It comes without a click.
    await reads('Yes. <img src=x onerror=alert(1)>');
    check(await inside(($) => !$('#talk img') && !$('#talk b')), 'a message became HTML');
    await reads('New');
    await fits('a conversation');
    // A file, as one picks it in the dialog.
    await tab.send('Page.setInterceptFileChooserDialog', { enabled: true });
    const pick = async (path) => {
      const chooser = tab.once('Page.fileChooserOpened');
      await press('#attach', 'Attach a file');
      const { backendNodeId } = await chooser;
      await tab.send('DOM.setFileInputFiles', { files: [path], backendNodeId });
    };
    await pick(more.attach[1]);
    await reads('notes.sh, 10 bytes');
    await press('#send');
    await reads('This file has another ending.');
    await press('#attach', 'Remove');
    await pick(more.attach[0]);
    await reads('scan.pdf, 390.6 KB');
    await fits('a file to send');
    await press('#send');
    await reads('With the file scan.pdf');
    check((await hand('file')) === 'scan.pdf', 'Ben got no file');
    await hand('answer');
    await reads('New');
    // What one is writing stays when the card looks again.
    await press('#words');
    await tab.type('Thanks');
    await press('#refresh');
    await sleep(300);
    check((await inside(($) => $('#words').value)) === 'Thanks', 'the draft is gone');
    await press('#seen');
    await until('the mark to go', ($) => $('#seen').hidden);
    check((await hand('unread')) === 0, 'it is still unread');
    await press('#send');
    await reads('To ben/books');
    await until('the field to be empty', ($) => $('#words').value === '');
    check((await hand('last')).replyTo === true, 'the message answers none');
    // Ben sends a file later on: it comes without a click, and one can save it.
    await hand('file for her');
    await reads('With the file sums/photo.png');
    await fits('a file that came');
    await press('#talk button', 'Download');
    await reads('Handed to your app');
    const [photo] = await tab.run(() => window.saved);
    check(photo.uri === 'file:///photo.png' && photo.mimeType === 'image/png', 'another file was saved', photo);
    // While nothing happens the answers are short.
    await tab.until('a short question', () => window.calls.at(-1).arguments.unless_rev !== undefined);
    await press('#up', 'Your contacts');
    await reads('Agents: books');

    // New messages.
    await hand('read');
    await open('klopf_inbox');
    await reads('No new messages.');
    await fits('no news');
    await hand('news');
    await open('klopf_inbox');
    await reads('The sums are ready.');
    await fits('new messages');
    await press('#people button', 'ben/books');
    await reads('Write to');
    await open('klopf_inbox');
    await press('#seen');
    await reads('Marked as read.');
    // Claude marks one itself, and looks after one it sent.
    await hand('news');
    await hand('news');
    await open('klopf_seen', { id: await hand('new id') });
    await reads('Up to the message from ben/books');
    await fits('marked as read');
    await open('klopf_status', { id: await hand('my id') });
    await reads('Delivered');
    await reads('To ben/books');
    await reads('Thanks');
    await fits('a message that arrived');
    // Ben's agent works on it, and the card looks by itself how it ends.
    await hand('works');
    await open('klopf_status', { id: await hand('my id') });
    await reads('books is working on it.');
    await fits('a message that is worked on');
    await hand('stops');
    await reads('books stopped before it was done.');
    await fits('a run that stopped');
    await open('klopf_status', { id: 'nothing' });
    await reads('There is no message with that ID');

    // A message Claude sent shows its conversation, and one that is refused says why.
    await open('klopf_request', { to: 'ben/books', text: 'From the chat' });
    await reads('From the chat');
    // The conversation looks by itself what becomes of it, until the answer is there.
    const newest = (what, css, words) => until(what, ($, css, words) => {
      const mine = [...$('#talk').querySelectorAll('.mine')].at(-1);
      return mine.textContent.includes('From the chat') && (mine.querySelector(css)?.textContent ?? '') === words;
    }, css, words);
    await hand('works');
    await newest('the work', '.wait', 'books is working on it.');
    await fits('a conversation that is worked on');
    await hand('stops');
    await newest('the end of the work', '.bad', 'books stopped before it was done.');
    await fits('a conversation with a run that stopped');
    await hand('answer');
    await newest('the answer alone', '.wait, .bad', '');
    await open('klopf_request', { to: 'ben/books', text: 'From a plain chat' }, { bare: true });
    await reads('Delivered.');
    await open('klopf_conversation', { contact: 'dora' });
    await reads('There is no contact with that name');

    // Files.
    const file = (path) => ({ from: 'ben/books', share: 'receipts', path });
    await open('klopf_read', file('november.csv'));
    await reads('bakery,12.40');
    await fits('a text');
    await press('#act', 'Download');
    await reads('Handed to your app');
    await open('klopf_read', file('long.txt'));
    await reads('line 12');
    check(!(await text()).includes('line 13'), 'all of a long text at once');
    await press('#all', 'Show more of it');
    await reads('line 40');
    await fits('a long text');
    for (const android of [false, true]) {
      await open('klopf_read', file('photo.png'), { android });
      await until('the image', ($) => $('#image').naturalWidth > 0);
      await fits(android ? 'an image on Android' : 'an image');
    }
    await open('klopf_read', file('scan.pdf'));
    await press('#act', 'Download');
    await reads('Handed to your app');
    const [scan] = await tab.run(() => window.saved);
    check(scan.uri === 'file:///scan.pdf' && scan.size === more.scan && scan.start === '%PDF-1.4', 'another file was saved', scan);
    await fits('a pdf');
    await open('klopf_read', file('scan.pdf'), { bare: true });
    await reads('This app offers no download.');
    await open('klopf_read', file('missing.txt'));
    await reads('There is no such file');

    // The folders, what is in one, and from there a file and back.
    await open('klopf_folders');
    await reads('From ben/books');
    await fits('the folders');
    await press('#rows button', 'receipts');
    await reads('november.csv');
    await reads('scan.pdf');
    await fits('a folder');
    await press('#rows button', 'sums');
    await reads('In receipts, from ben/books');
    await reads('13 entries');
    check((await inside(($) => $('#rows').children.length)) === 8, 'it does not begin with eight');
    await fits('a long folder');
    await press('#act', 'Show more');
    await reads('table-12.csv');
    await press('#rows button', 'table-12.csv');
    await reads('From ben/books, folder receipts/sums');
    await fits('a file from its folder');
    await press('#act', 'Download');
    await reads('Handed to your app');
    await press('#up', 'sums');
    await reads('photo.png');
    await press('#rows button', 'photo.png');
    await until('the image', ($) => $('#image').naturalWidth > 0);
    await press('#up', 'sums');
    await reads('table-01.csv');
    check(await inside(($) => $('#image').hidden), 'the image of before is still there');
    await press('#up', 'receipts');
    await reads('november.csv');
    await press('#up', 'All folders');
    await reads('Folders you may read');
    // A place with little room, and an app that calls no tools for the card.
    await open('klopf_list', { from: 'ben/books', share: 'receipts', path: 'sums' }, { maxHeight: 400 });
    await reads('13 entries');
    check((await inside(($) => $('#rows').children.length)) === 5, 'it takes more than there is room for');
    await open('klopf_list', { from: 'ben/books', share: 'receipts' }, { bare: true });
    await reads('november.csv');
    check(await inside(($) => ![...$('main').querySelectorAll('button')].some((b) => b.checkVisibility())), 'a button that does nothing');
    await open('klopf_list', { from: 'ben/books', share: 'nothing' });
    await until('why not', ($) => $('#say').classList.contains('bad') && !$('.bones'));
    if (more.photo) {
      // The profile: a tap on the picture, and the card makes the photo a small square.
      await open('klopf_profile');
      await reads('Office Mac');
      await fits('the profile');
      const chooser = tab.once('Page.fileChooserOpened');
      await press('#change', 'Change the picture');
      const { backendNodeId } = await chooser;
      await tab.send('DOM.setFileInputFiles', { files: [more.photo], backendNodeId });
      await reads('Saved. Your contacts get the new picture');
      await until('the picture', ($) => !$('#picture').hidden && $('#picture').naturalWidth === 256);
      await fits('the profile with a picture');
      await press('#remove', 'Remove the picture');
      await reads('The picture is removed.');
      check(await inside(($) => $('#picture').hidden), 'the picture stayed');
    }
  },

  async times() {
    const measured = {};
    const p = (all, part) => all.sort((a, b) => a - b)[Math.min(all.length - 1, Math.ceil(all.length * part) - 1)];
    // From the press to the moment the card stands in the page and is drawn.
    const time = (words, selector) =>
      tab.run(
        (words, selector) =>
          new Promise((done) => {
            const form = document.getElementById('ask-text').form;
            const button = selector ? document.querySelector(selector) : form.querySelector('button');
            if (words) document.getElementById('ask-text').value = words;
            const old = document.getElementById('last');
            const from = performance.now();
            let reacts = null;
            const look = () => {
              if (reacts === null && button.disabled) reacts = performance.now() - from;
              const now = document.getElementById('last');
              if (now && now !== old) return requestAnimationFrame(() => done({ reacts: reacts ?? performance.now() - from, card: performance.now() - from }));
              requestAnimationFrame(look);
            };
            button.click();
            look();
          }),
        words,
        selector,
      );
    const add = (name, ms) => (measured[name] ??= []).push(ms);
    for (let n = 0; n < more.runs; n++) {
      // Every run starts with the same, empty conversation.
      await tab.go(url + '/');
      const clear = async () => {
        const body = new URLSearchParams({ token: document.querySelector('meta[name="klopf-token"]').content });
        await (await fetch('/chat/clear', { method: 'POST', body })).text();
      };
      await tab.run(clear);
      await tab.go(url + '/');
      const list = await time(null, 'button[name="do"][value="contacts"]');
      add('a shortcut answers the press', list.reacts);
      add('the list of contacts', list.card);
      add('a question to its card', (await time('Was darf Ben hier?')).card);
    }
    for (const [name, limit] of [['a shortcut answers the press', 100], ['the list of contacts', 300], ['a question to its card', 500]]) {
      const all = measured[name];
      console.log(`${name}: ${all.length} runs, median ${p(all, 0.5).toFixed(0)} ms, p95 ${p(all, 0.95).toFixed(0)} ms, limit ${limit} ms`);
      check(p(all, 0.95) < limit, `${name} takes too long`);
    }
  },
};

/// Nothing runs out of the window sideways.
async function answerOrPageFits() {
  const wide = await tab.run(() => document.documentElement.scrollWidth - innerWidth);
  check(wide <= 0, `the page is ${wide} pixels wider than the window`);
}

let failed;
try {
  if (url === undefined) throw new Error('no scene');
  await flows[flow]();
  check(tab.errors.length === 0, "the page's script failed", tab.errors);
} catch (e) {
  failed = e;
}
if (process.env.KLOPF_PICTURES) await tab.picture(`${process.env.KLOPF_PICTURES}/${flow}-${look.name}.png`).catch(() => {});
await tab.close();
if (failed) {
  console.error(failed.stack);
  if (tab.errors.length) console.error('In the page: ' + tab.errors.join('\n'));
}
process.exit(failed ? 1 : 0);
