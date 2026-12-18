// Klopf web UI script. Pages and forms work without it; it adds Copy buttons, answers forms
// in place, live updates and the landing pages, which need it because a link's fragment
// never reaches the server. All visible strings come from the page, not from this file.
(() => {
  'use strict';

  document.documentElement.classList.add('js');
  const token = document.querySelector('meta[name="klopf-token"]')?.content || '';
  // The title without its number. It names this Klopf, so it changes with the name.
  const unnumbered = (title) => title.replace(/^\(\d+\) /, '');
  let brand = unnumbered(document.title);

  const api = (path, init = {}) =>
    fetch('/api' + path, {
      ...init,
      headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' },
    });

  // ---------- Copy ----------

  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.setAttribute('readonly', '');
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      let ok = false;
      try {
        ok = document.execCommand('copy');
      } catch {}
      ta.remove();
      return ok;
    }
  }

  document.addEventListener('click', async (e) => {
    const b = e.target.closest('button[data-copy]');
    if (!b) return;
    if (!(await copyText(b.dataset.copy))) return;
    b.dataset.label ??= b.textContent;
    b.textContent = b.dataset.copied || b.dataset.label;
    clearTimeout(b._klopfTimer);
    b._klopfTimer = setTimeout(() => (b.textContent = b.dataset.label), 2000);
  });

  // ---------- forms answer in place ----------

  // Under a conversation stand two fields: a note for the contact, and a question for
  // Klopf. What happens in one changes nothing of the other. A note not sent yet stays as
  // it is while Klopf is asked, with who gets it and the file it points to; a question not
  // asked yet stays while a note is sent. Each stays in its own field.
  function otherField(f) {
    const path = location.pathname;
    if (f.closest('.modes__pane--klopf')) {
      const pane = document.querySelector('.modes__pane--write');
      const q = new URLSearchParams(location.search);
      return pane && { path, pane, to: q.get('to'), attach: q.get('attach') };
    }
    const asked = f.closest('.modes__pane--write') && document.getElementById('aside-text')?.value;
    return asked ? { path, asked } : null;
  }

  function putBack(kept) {
    // Only on the same conversation: a button that led elsewhere takes nothing along.
    if (!kept || location.pathname !== kept.path) return;
    if (kept.pane) {
      const fresh = document.querySelector('.modes__pane--write');
      if (!fresh) return;
      fresh.replaceWith(kept.pane);
      const q = new URLSearchParams(location.search);
      if (kept.to) q.set('to', kept.to);
      if (kept.attach) q.set('attach', kept.attach);
      history.replaceState(null, '', location.pathname + (q.size ? '?' + q : ''));
    } else {
      const field = document.getElementById('aside-text');
      if (field && !field.value) field.value = kept.asked;
    }
  }

  document.addEventListener('submit', async (e) => {
    const f = e.target;
    if (!(f instanceof HTMLFormElement) || f.method.toLowerCase() !== 'post') return;
    e.preventDefault();
    // The button that was pressed sends its name and value, as without the script.
    const body = new URLSearchParams(new FormData(f, e.submitter));
    const kept = otherField(f);
    f.querySelectorAll('button').forEach((b) => (b.disabled = true));
    try {
      const r = await fetch(f.action, { method: 'POST', body });
      swap(await r.text());
      putBack(kept);
    } catch {
      f.querySelectorAll('button').forEach((b) => (b.disabled = false));
    }
  });

  document.addEventListener('change', (e) => {
    if (e.target.matches?.('[data-autosubmit]')) e.target.form.requestSubmit();
  });

  // The profile picture: the browser crops the photo to a square of 256 pixels and makes it
  // small enough to travel with the card, then sends it as the form's field.
  document.addEventListener('change', async (e) => {
    const input = e.target;
    if (!input.matches?.('[data-picture]') || !input.files?.[0]) return;
    const form = input.form;
    const max = Number(input.dataset.max) || 46080;
    try {
      const bitmap = await createImageBitmap(input.files[0]);
      const side = Math.min(bitmap.width, bitmap.height);
      const canvas = document.createElement('canvas');
      canvas.width = canvas.height = 256;
      canvas.getContext('2d').drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, 256, 256);
      let blob = null;
      for (const quality of [0.9, 0.8, 0.7, 0.6, 0.5, 0.4]) {
        blob = await new Promise((done) => canvas.toBlob(done, 'image/jpeg', quality));
        if (blob && blob.size <= max) break;
      }
      if (!blob || blob.size > max) throw new Error('too large');
      const data = await new Promise((done, fail) => {
        const reader = new FileReader();
        reader.onload = () => done(String(reader.result));
        reader.onerror = fail;
        reader.readAsDataURL(blob);
      });
      form.querySelector('input[name="picture"]').value = data;
      form.requestSubmit();
    } catch {
      alert(input.dataset.tooLarge);
    } finally {
      input.value = '';
    }
  });

  // "No, keep it" and "Cancel": the same page again, in place. Without the script the link
  // loads it.
  document.addEventListener('click', async (e) => {
    const a = e.target.closest('a[data-swap]');
    if (!a || e.metaKey || e.ctrlKey || e.shiftKey || e.button !== 0) return;
    e.preventDefault();
    try {
      swap(await (await fetch(a.href)).text(), a.hash);
    } catch {
      location.href = a.href;
    }
  });

  // ---------- where the page stands ----------

  // Scrolls to `el` unless one sees its beginning already.
  // A place inside something folded, or the fold itself, opens on the way there.
  function unfold(el) {
    for (let d = el?.closest('details'); d; d = d.parentElement?.closest('details')) d.open = true;
    return el;
  }
  function unfoldHash() {
    const el = location.hash.length > 1 ? document.getElementById(location.hash.slice(1)) : null;
    if (el?.closest('details:not([open])')) unfold(el).scrollIntoView({ block: 'start' });
  }

  function show(el) {
    const r = el.getBoundingClientRect();
    const top = parseFloat(getComputedStyle(el).scrollMarginTop) || 0;
    const seen = r.top >= top && (r.bottom <= innerHeight || r.top < innerHeight / 3);
    if (!seen) el.scrollIntoView({ block: 'start' });
  }

  const atEnd = () => innerHeight + scrollY >= document.documentElement.scrollHeight - 40;
  const toEnd = () => scrollTo(0, document.documentElement.scrollHeight);

  // A conversation opens at what waits for a decision, or else at its end.
  function openAt() {
    const s = document.querySelector('[data-start]');
    // On a phone `/people` is the list: Klopf's conversation is there, but not shown.
    if (!s || document.getElementById('main').dataset.page === 'people') return false;
    if (s.dataset.start === 'end') toEnd();
    else s.scrollIntoView({ block: 'start' });
    return true;
  }

  function swap(html, hash) {
    const doc = new DOMParser().parseFromString(html, 'text/html');
    const main = doc.getElementById('main');
    if (!main) {
      document.body.textContent = doc.body.textContent;
      return;
    }
    const side = doc.getElementById('side');
    const oldSide = document.getElementById('side');
    const places = scrolled();
    const from = location.pathname;
    const app = doc.querySelector('.app');
    const oldApp = document.querySelector('.app');
    // A PIN or a key that shows once stays while one does something else on the page.
    const old = document.getElementById('main');
    if (old?.dataset.page === main.dataset.page && ['home', 'apps'].includes(main.dataset.page)) keepAnswers(old, main);
    // The frame changes (the first start has no side list): take the whole of it.
    if (app && oldApp && !side !== !oldSide) oldApp.replaceWith(app);
    else document.getElementById('main').replaceWith(main);
    if (side && oldSide) oldSide.replaceWith(side);
    document.title = doc.title;
    brand = unnumbered(doc.title);
    // The address without the place on the page: that place is shown below.
    const [url, place] = (main.dataset.url || '').split('#');
    if (url && url + (hash || '') !== location.pathname + location.search + location.hash) history.replaceState(null, '', url);
    scrollBack(places);
    // The page is current now: take the rev it was made at, or else the next one, as the
    // baseline instead of reloading.
    rev = pageRev();
    holdUntil = main.querySelector('.feedback, .notice-line, #answer') ? Date.now() + 5000 : 0;
    setTimeout(poll, 700);
    const answer = main.querySelector('.ask, .feedback, #invite-card [data-copy]');
    // A switch keeps the focus, so the keyboard can go on to the next one.
    const toggle = answer?.closest('form')?.querySelector('input[type="checkbox"]');
    const there = document.getElementById(place || (hash || '').slice(1));
    // A field that still needs words: one can type at once.
    const focus = main.querySelector('[data-focus]') || toggle || answer || there;
    if (focus) {
      if (!focus.matches('button, input, textarea, select, a')) focus.setAttribute('tabindex', '-1');
      focus.focus({ preventScroll: true });
    }
    init();
    // To where something happened.
    // In Klopf's conversation to what was just asked or pressed, with as much of the answer
    // below it as fits; elsewhere only if one does not see it yet.
    if (there && place && main.dataset.page === 'home') there.scrollIntoView({ block: 'start' });
    else if (there) show(unfold(there));
    if (answer) show(answer);
    else if (!there && !openAt() && url && url.split('?')[0] !== from) scrollTo(0, 0);
  }

  // ---------- a note, or a question for Klopf ----------

  // Which of the two fields under a conversation shows is the person's choice. The address
  // names it, so a reload and an update of the page keep it. No text moves.
  document.addEventListener('change', (e) => {
    if (!e.target.matches?.('.modes__radio')) return;
    const q = new URLSearchParams(location.search);
    if (e.target.value) q.set('klopf', '1');
    else q.delete('klopf');
    history.replaceState(null, '', location.pathname + (q.size ? '?' + q : ''));
  });

  // ---------- who gets a note ----------

  // The address names the receiver, so a reload of the page keeps it.
  function nameReceiver(agent) {
    const q = new URLSearchParams(location.search);
    if (agent) q.set('to', agent);
    else q.delete('to');
    history.replaceState(null, '', location.pathname + (q.size ? '?' + q : ''));
  }

  document.addEventListener('change', (e) => {
    if (e.target.matches?.('.note__to')) nameReceiver(e.target.value);
  });

  // "Answer books" chooses books and goes to the field; words already written stay.
  document.addEventListener('click', (e) => {
    const a = e.target.closest('[data-answer]');
    const to = document.querySelector('.note__to');
    const field = document.getElementById('note-text');
    if (!a || !to || !field || ![...to.options].some((o) => o.value === a.dataset.answer)) return;
    e.preventDefault();
    // "Answer" is the choice to write: the note field shows, also where the question for
    // Klopf did.
    const write = document.getElementById('mode-write');
    if (write && !write.checked) {
      write.checked = true;
      write.dispatchEvent(new Event('change', { bubbles: true }));
    }
    to.value = a.dataset.answer;
    nameReceiver(to.value);
    a.parentElement.remove();
    field.focus();
  });

  // ---------- live updates ----------

  // A live page says at which rev it was made, so that what finishes before the next poll is
  // not missed.
  function pageRev() {
    const n = Number(document.getElementById('main')?.dataset.rev);
    return n > 0 ? n : null;
  }

  // The answer to a form stays long enough to be read before a change reloads the page.
  let holdUntil = 0;

  let rev = pageRev();
  // Online or not shows in the head of the side list: a change reloads it.
  let online = null;

  function setBadge(id, n) {
    const b = document.getElementById(id);
    if (!b) return;
    b.textContent = String(n);
    b.hidden = n === 0;
  }

  // The lists in a window over the page stay where they were scrolled to, as long as they
  // show the same place.
  function scrolled() {
    const at = document.getElementById('main')?.dataset.url;
    return [...document.querySelectorAll('[data-scroll]')].map((x) => [x.dataset.scroll, x.scrollTop, at]);
  }

  function scrollBack(places) {
    const now = document.getElementById('main')?.dataset.url;
    for (const [name, top, at] of places) {
      const x = document.querySelector(`[data-scroll="${name}"]`);
      if (x && at === now) x.scrollTop = top;
    }
  }

  // A field that holds something else than the page came with. What saves itself at once does
  // not count, nor who gets the note: the address names them.
  function changed(x) {
    if (x.matches('[data-autosubmit], [type="hidden"], [readonly], .note__to, .modes__radio')) return false;
    if (x.type === 'checkbox' || x.type === 'radio') return x.checked !== x.defaultChecked;
    if (x.tagName === 'SELECT') {
      const first = [...x.options].findIndex((o) => o.defaultSelected);
      return x.selectedIndex !== Math.max(first, 0);
    }
    return x.value !== x.defaultValue;
  }

  // Someone is typing or answering a question: do not pull the page from under them. Words
  // not sent yet, a box ticked and a changed "When a message arrives" count until then.
  function busy(page) {
    // Under a window, only the window counts.
    const main = page.querySelector('.modal') || page;
    const a = document.activeElement;
    const typing = a && main.contains(a) && /^(INPUT|TEXTAREA|SELECT)$/.test(a.tagName) && a.type !== 'checkbox' && !a.matches('.modes__radio');
    // Words in the note field stay, focused or not, also those the page came with.
    const note = [...main.querySelectorAll('.note__text')].some((t) => t.value.trim() !== '');
    const typed = [...main.querySelectorAll('input, textarea, select')].some(changed);
    return typing || note || typed || main.querySelector('.ask') || main.querySelector('.on-message form[data-dirty], form[data-dirty] .on-message');
  }

  document.addEventListener('input', (e) => {
    const form = e.target.closest && e.target.closest('.on-message form, .on-message');
    const f = form && (form.tagName === 'FORM' ? form : form.closest('form'));
    if (f) f.dataset.dirty = '1';
  });

  // Parts that only the answer to a form shows, like a new invite, are empty in a reload.
  // Keep them, unless the reload names the invite as used.
  function keepAnswers(main, fresh) {
    for (const old of main.querySelectorAll('[data-keep][id]')) {
      const slot = fresh.querySelector('#' + CSS.escape(old.id));
      if (!slot || !slot.hasAttribute('data-keep') || slot.childElementCount > 0) continue;
      const used = (slot.dataset.used || '').split(' ');
      if (old.dataset.invite && used.includes(old.dataset.invite)) continue;
      slot.replaceWith(old);
    }
  }

  // The side list follows every change, also while someone types; the main part only on a live
  // page that nobody is using right now.
  let sideRev = null;

  async function refresh(now) {
    const main = document.getElementById('main');
    const side = document.getElementById('side');
    const live = main && main.hasAttribute('data-live');
    if (!live && !side) return true;
    const wait = live && (busy(main) || Date.now() < holdUntil);
    if (wait && (!side || sideRev === now)) return false;
    const at = location.pathname + location.search;
    const r = await fetch(at, { headers: { 'X-Klopf-Live': '1' } });
    const doc = new DOMParser().parseFromString(await r.text(), 'text/html');
    if (doc.title) {
      brand = unnumbered(doc.title);
      document.title = doc.title;
    }
    const freshSide = doc.getElementById('side');
    if (side && freshSide) {
      const top = side.scrollTop;
      side.replaceWith(freshSide);
      freshSide.scrollTop = top;
      paintTheme();
    }
    sideRev = now;
    if (!live) return true;
    if (wait) return false;
    const fresh = doc.getElementById('main');
    // Another receiver chosen meanwhile: this answer still has the old one.
    if (!fresh || busy(main) || at !== location.pathname + location.search) return false;
    keepAnswers(main, fresh);
    const places = scrolled();
    // Who reads the newest line of a conversation keeps reading the newest line.
    const follow = atEnd() && fresh.querySelector('[data-start]');
    // What someone folded open stays open.
    const open = new Set([...main.querySelectorAll('details[open][id]')].map((d) => d.id));
    for (const d of fresh.querySelectorAll('details[id]')) if (open.has(d.id)) d.open = true;
    // Something new above what one reads must not push it away: the answer stays in place.
    const before = main.querySelector('#last')?.getBoundingClientRect().top;
    main.replaceWith(fresh);
    scrollBack(places);
    const answer = fresh.querySelector('#last');
    if (follow) toEnd();
    else if (answer && before !== undefined && before < innerHeight) scrollBy(0, answer.getBoundingClientRect().top - before);
    init();
    return true;
  }

  async function poll() {
    let s;
    try {
      const r = await api('/status');
      if (!r.ok) return;
      s = await r.json();
    } catch {
      return;
    }
    setBadge('badge-activity', s.unread);
    const waiting =
      (s.approvals || 0) + (s.held || 0) + (s.heldIn || 0) + (s.asks || 0) + (s.endingGrants || 0) + (s.pausedAgents || []).length + (s.notes || 0);
    const n = s.pendingKnocks + s.unread + waiting;
    document.title = (n > 0 ? `(${n}) ` : '') + brand;
    const turned = online !== null && s.online !== online;
    online = s.online;
    if (rev !== null && (s.rev !== rev || turned) && !(await refresh(s.rev))) return;
    rev = s.rev;
  }

  // ---------- landing pages ----------

  function para(text, cls) {
    const p = document.createElement('p');
    p.className = cls;
    p.setAttribute('role', 'status');
    p.textContent = text;
    return p;
  }

  // Base58 (Bitcoin alphabet) to bytes as hex; null when the text is not base58 of n bytes.
  const B58 = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';
  function base58Hex(text, n) {
    if (!/^[1-9A-HJ-NP-Za-km-z]+$/.test(text)) return null;
    let v = 0n;
    for (const c of text) v = v * 58n + BigInt(B58.indexOf(c));
    const zeros = text.match(/^1*/)[0].length;
    let hex = v === 0n ? '' : v.toString(16);
    if (hex.length % 2) hex = '0' + hex;
    hex = '00'.repeat(zeros) + hex;
    return hex.length === n * 2 ? hex : null;
  }

  // A device ID: base58, or 64 hex characters as in earlier links. Gives it as hex.
  function deviceHex(text) {
    if (/^[0-9a-fA-F]{64}$/.test(text)) return text.toLowerCase();
    return text.length >= 43 && text.length <= 44 ? base58Hex(text, 32) : null;
  }

  // An invite secret: base58 of 10 bytes, or 26 base32 characters as in earlier links.
  function secretOk(text) {
    return /^[a-zA-Z2-7]{26}$/.test(text) || base58Hex(text, 10) !== null;
  }

  function initLanding() {
    const box = document.getElementById('landing');
    if (!box) return;
    const ok = document.getElementById('landing-ok');
    const bad = document.getElementById('landing-bad');
    let frag = location.hash.slice(1);
    try {
      frag = decodeURIComponent(frag);
    } catch {}
    frag = frag.trim();
    const invite = location.pathname !== '/c';
    const [idPart, secret, ...rest] = frag.split('.');
    const id = deviceHex(idPart);
    const valid = !!id && rest.length === 0 && invite === (secret !== undefined) && (!invite || secretOk(secret));
    ok.hidden = !valid;
    bad.hidden = valid;
    if (!valid) return;

    const result = document.getElementById('landing-result');
    result.replaceChildren();

    // Other daemons on this computer: the same link, on their port.
    const others = document.getElementById('landing-others');
    const buttons = others.querySelectorAll('a[data-port]');
    for (const a of buttons) a.href = `http://klopf.localhost:${a.dataset.port}${location.pathname}${location.hash}`;
    const own = id === others.dataset.own;
    document.getElementById('landing-actions').hidden = own;
    if (own) {
      document.getElementById('landing-q').textContent = invite ? others.dataset.ownInvite : others.dataset.ownAddress;
      document.getElementById('landing-note').textContent = '';
      document.getElementById('landing-others-q').textContent = buttons.length ? others.dataset.pick : others.dataset.send;
      others.hidden = false;
      return;
    }
    document.getElementById('landing-q').textContent = box.dataset.question.replace('{id}', id.slice(0, 8));
    document.getElementById('landing-note').textContent = invite ? box.dataset.invite : box.dataset.address;
    document.getElementById('landing-others-q').textContent = others.dataset.notYou;
    others.hidden = buttons.length === 0;
    const confirm = document.getElementById('landing-confirm');
    confirm.disabled = false;
    confirm.onclick = async () => {
      confirm.disabled = true;
      const p = para(box.dataset.working, 'feedback');
      result.replaceChildren(p);
      try {
        const r = await api('/link', { method: 'POST', body: JSON.stringify({ target: 'klopf:' + frag }) });
        const j = await r.json();
        if (!r.ok) {
          p.textContent = j.error;
          p.className = 'feedback bad';
          confirm.disabled = false;
          return;
        }
        p.textContent = j.message;
        p.className = 'feedback ' + (j.outcome === 'linked' || j.outcome === 'knocked' ? 'ok' : 'bad');
        if (j.outcome === 'linked') {
          const a = document.createElement('a');
          a.className = 'button';
          a.href = '/contacts/' + encodeURIComponent(j.deviceId);
          a.textContent = box.dataset.choose.replace('{name}', j.name);
          const wrap = document.createElement('p');
          wrap.append(a);
          result.append(wrap);
        }
        rev = null;
      } catch {
        p.textContent = box.dataset.error;
        p.className = 'feedback bad';
        confirm.disabled = false;
      }
    };
  }

  window.addEventListener('hashchange', initLanding);

  // ---------- what a contact shows us ----------

  // The last answer per contact, so a live reload shows it at once instead of "Asking…".
  const remoteCache = new Map();

  function renderRemote(box, answer) {
    const list = document.getElementById('remote-agents');
    if (!list) return;
    if (!answer.ok) {
      list.replaceChildren(para(answer.error, 'feedback bad'));
      return;
    }
    if (answer.agents.length === 0) {
      const p = document.createElement('p');
      p.className = 'hint';
      p.textContent = box.dataset.empty;
      list.replaceChildren(p);
      return;
    }
    const ul = document.createElement('ul');
    ul.className = 'rows';
    for (const a of answer.agents) {
      const li = document.createElement('li');
      li.className = 'row';
      const div = document.createElement('div');
      div.className = 'grow';
      const name = document.createElement('strong');
      name.textContent = a.name;
      const desc = document.createElement('span');
      desc.className = 'muted';
      desc.textContent = a.description;
      div.append(name, document.createElement('br'), desc);
      li.append(div);
      ul.append(li);
    }
    list.replaceChildren(ul);
  }

  async function initRemote() {
    const box = document.getElementById('what-they-show');
    if (!box || box.hasAttribute('data-loaded')) return;
    const id = box.dataset.contact;
    if (remoteCache.has(id)) renderRemote(box, remoteCache.get(id));
    else document.getElementById('remote-agents').replaceChildren(para(box.dataset.loading, 'hint'));
    let answer;
    try {
      const r = await api('/contacts/' + encodeURIComponent(id) + '/agents');
      const j = await r.json();
      answer = r.ok ? { ok: true, agents: j } : { ok: false, error: j.error || box.dataset.error };
    } catch {
      answer = { ok: false, error: box.dataset.error };
    }
    remoteCache.set(id, answer);
    // The page may have been replaced while we waited: render into the current one.
    const now = document.getElementById('what-they-show');
    if (now && now.dataset.contact === id && !now.hasAttribute('data-loaded')) renderRemote(now, answer);
  }

  // ---------- "For" on the share page ----------

  // The page did not wait for the contact's agents: ask now and fill in the list. The texts
  // come from the page. Names are set as text, never as markup.
  async function initShareTo() {
    const sel = document.querySelector('select[data-ask-agents]');
    if (!sel || sel.dataset.asking) return;
    sel.dataset.asking = '1';
    let names = null;
    try {
      const r = await api('/contacts/' + encodeURIComponent(sel.dataset.askAgents) + '/agents');
      if (r.ok) names = (await r.json()).map((a) => a.name).filter((n) => typeof n === 'string');
    } catch {}
    if (!sel.isConnected) return;
    const hint = document.getElementById('share-to-hint');
    if (!names) {
      if (hint) hint.textContent = hint.dataset.unreachable;
      return;
    }
    for (const n of names) {
      if (![...sel.options].some((o) => o.value === n)) sel.add(new Option(n, n));
    }
    if (sel.hasAttribute('data-pick-first') && !sel.dataset.touched && names.length) sel.value = names[0];
    const form = sel.form;
    const list = form?.querySelector('input[name="peer_agents"]');
    const reach = form?.querySelector('input[name="peer_reach"]');
    if (list) list.value = names.join(',');
    if (reach) reach.value = '1';
    sel.removeAttribute('data-ask-agents');
    hint?.remove();
  }

  document.addEventListener('change', (e) => {
    if (e.target.matches?.('select[data-ask-agents]')) e.target.dataset.touched = '1';
  });

  // ---------- colors ----------

  const THEMES = ['auto', 'light', 'dark'];

  function theme() {
    try {
      const t = localStorage.getItem('klopf-theme');
      return THEMES.includes(t) ? t : 'auto';
    } catch {
      return 'auto';
    }
  }

  // The side list is replaced after a form and on a change, so the button is set up again each time.
  function paintTheme() {
    const t = theme();
    if (t === 'auto') delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = t;
    const b = document.getElementById('theme');
    if (!b) return;
    b.dataset.mode = t;
    const label = b.dataset['text' + t[0].toUpperCase() + t.slice(1)];
    b.setAttribute('aria-label', label);
    b.title = label;
    b.hidden = false;
  }

  document.addEventListener('click', (e) => {
    if (!e.target.closest?.('#theme')) return;
    const next = THEMES[(THEMES.indexOf(theme()) + 1) % THEMES.length];
    try {
      if (next === 'auto') localStorage.removeItem('klopf-theme');
      else localStorage.setItem('klopf-theme', next);
    } catch {}
    paintTheme();
  });

  // Another tab changed it.
  window.addEventListener('storage', (e) => {
    if (e.key === 'klopf-theme') paintTheme();
  });

  // ---------- the window over a page ----------

  // Escape closes it, as its ✕ does.
  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape') return;
    const close = document.querySelector('.modal__close');
    if (close) {
      e.preventDefault();
      location.href = close.href;
    }
  });

  // ---------- start ----------

  function init() {
    paintTheme();
    initLanding();
    initRemote();
    initShareTo();
  }

  // How long a program has been writing.
  setInterval(() => {
    for (const x of document.querySelectorAll('[data-secs]')) {
      x.dataset.secs = String(Number(x.dataset.secs) + 1);
      x.textContent = x.dataset.unit.replace('0', x.dataset.secs);
    }
  }, 1000);

  init();
  unfoldHash();
  window.addEventListener('hashchange', unfoldHash);
  // Only a page one goes to: after a reload and "back" the browser knows the place.
  if (!location.hash && performance.getEntriesByType('navigation')[0]?.type === 'navigate' && openAt()) {
    const at = scrollY;
    document.fonts?.ready.then(() => scrollY === at && openAt());
  }
  poll();
  setInterval(poll, 3000);
})();
