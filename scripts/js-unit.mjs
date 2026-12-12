// Teste unitare pentru logica din web/js care nu poate fi verificată de ui-smoke (care doar încarcă pagina și citește erorile din consolă).
//   node scripts/js-unit.mjs
// Nu pornește un browser: extrage din fișiere blocurile reale (api, softReload, handlerul de taste din lightbox) și le rulează cu stub-uri.
import fs from 'node:fs';
import path from 'node:path';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';

const js = f => fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'web', 'js', f), 'utf8').replace(/\r\n/g, '\n');
const between = (src, from, to, what) => {
  const a = src.indexOf(from), b = src.indexOf(to, a);
  assert.ok(a >= 0 && b > a, `nu găsesc blocul ${what}: ${from} … ${to}`);
  return src.slice(a, b);
};
// ordinea de rezolvare: `ctx` (stub-urile testului), apoi globalele Node (Error, JSON, setTimeout…), apoi un stub inofensiv (callable) pentru restul
const dummy = () => new Proxy(function () {}, { get: (_, k) => (k === Symbol.toPrimitive ? () => '' : k === 'then' ? undefined : dummy()), apply: () => dummy() });
const scope = ctx => new Proxy(ctx, { has: () => true, get: (t, k) => (k === Symbol.unscopables ? undefined : k in t ? t[k] : k in globalThis ? globalThis[k] : dummy()) });
const run = (code, ctx) => new Function('ctx', `with (ctx) { ${code} }`)(scope(ctx));
let n = 0;
const test = async (name, fn) => { await fn(); n++; console.log('ok  ' + name); };

// ---------- api() din core.js ----------
const apiCode = between(js('core.js'), 'const HTTP_MSG', 'function el(', 'api');
function makeApi({ fetchImpl, dirty = false }) {
  const calls = { replace: [], toasts: [] };
  const ctx = {
    fetch: fetchImpl, FAM: { dirty }, location: { replace: u => calls.replace.push(u) }, toast: (m, ms) => calls.toasts.push([m, ms]),
  };
  const { api } = run(apiCode + '; return { api };', ctx);
  return { api, calls };
}
const resp = (status, body, statusText = '') => ({ status, ok: status >= 200 && status < 300, statusText, json: async () => { if (body === undefined) throw new Error('not json'); return body; } });

await test('api: rețea căzută -> mesaj clar și status 0', async () => {
  const { api } = makeApi({ fetchImpl: async () => { throw new TypeError('Failed to fetch'); } });
  await assert.rejects(api('/x'), e => e.status === 0 && /Serverul nu răspunde/.test(e.message) && !/Failed to fetch/.test(e.message));
});
await test('api: eroare non-JSON cu statusText gol nu mai dă mesaj gol', async () => {
  const { api } = makeApi({ fetchImpl: async () => resp(500, undefined, '') });
  await assert.rejects(api('/x'), e => e.status === 500 && e.message === 'Eroare HTTP 500');
});
await test('api: 429 și 503 au mesaje proprii, detail-ul serverului are prioritate', async () => {
  let { api } = makeApi({ fetchImpl: async () => resp(429, undefined) });
  await assert.rejects(api('/x'), e => e.status === 429 && /Prea multe cereri/.test(e.message));
  ({ api } = makeApi({ fetchImpl: async () => resp(503, undefined) }));
  await assert.rejects(api('/x'), e => e.status === 503 && /nu e gata/.test(e.message));
  ({ api } = makeApi({ fetchImpl: async () => resp(429, { detail: 'Prea multe încercări. Mai așteaptă 4 min.' }) }));
  await assert.rejects(api('/x'), e => e.message === 'Prea multe încercări. Mai așteaptă 4 min.');
});
await test('api: succes întoarce JSON-ul; antetul X-PFH se trimite', async () => {
  let seen; const { api } = makeApi({ fetchImpl: async (u, o) => { seen = o; return resp(200, { a: 1 }); } });
  assert.deepEqual(await api('/x', { headers: { 'Content-Type': 'application/json' } }), { a: 1 });
  assert.equal(seen.headers['X-PFH'], '1'); assert.equal(seen.headers['Content-Type'], 'application/json');
});
await test('api: 401 fără lucru nesalvat duce la login', async () => {
  const { api, calls } = makeApi({ fetchImpl: async () => resp(401, { detail: 'Autentificare necesară.' }) });
  await assert.rejects(api('/x'), e => e.status === 401);
  assert.deepEqual(calls.replace, ['/login']);
});
await test('api: 401 cu fișa de persoană nesalvată NU scoate din pagină; avertizează o singură dată', async () => {
  const { api, calls } = makeApi({ fetchImpl: async () => resp(401, { detail: 'x' }), dirty: true });
  await assert.rejects(api('/x')); await assert.rejects(api('/y')); await assert.rejects(api('/z'));
  assert.deepEqual(calls.replace, []);
  assert.equal(calls.toasts.length, 1); assert.equal(calls.toasts[0][1], 0, 'mesajul rămâne până îl citești');
  assert.match(calls.toasts[0][0], /Modificările nesalvate/);
});

// ---------- softReload() din viewer.js ----------
const viewerSrc = js('viewer.js');
const reloadStart = viewerSrc.indexOf('let lbStale'), reloadFn = viewerSrc.indexOf('function lbReloadIfStale');
assert.ok(reloadStart >= 0 && reloadFn > reloadStart, 'nu găsesc blocul softReload');
const reloadCode = viewerSrc.slice(reloadStart, viewerSrc.indexOf('\n', reloadFn));   // până la capătul liniei lbReloadIfStale
function makeReload(over = {}) {
  const state = { open: false, view: 'library', mode: 'gallery', sim: null, sel: new Set(), ...over }, loads = [], pillCls = new Set();
  const ctx = {
    S: state, loadGallery: a => loads.push(a),
    $: () => ({ classList: { contains: () => state.open } }),
    pill: { textContent: '', classList: { add: c => pillCls.add(c) } },
  };
  const api = run(reloadCode + '; return { softReload, lbReloadIfStale };', ctx);
  return { state, loads, pillCls, ...api };
}
const tick = () => new Promise(r => setTimeout(r, 5));
await test('softReload: lightbox închis -> reîncarcă imediat', () => { const r = makeReload(); r.softReload(); assert.deepEqual(r.loads, [true]); });
await test('softReload: lightbox deschis -> lista NU se schimbă; se reîncarcă o dată după închidere', async () => {
  const r = makeReload({ open: true }); r.softReload(); r.softReload();
  assert.deepEqual(r.loads, [], 'S.items rămâne neatins sub poza deschisă');
  r.state.open = false; r.lbReloadIfStale(); await tick();
  assert.deepEqual(r.loads, [true]);
  r.lbReloadIfStale(); await tick(); assert.deepEqual(r.loads, [true], 'a doua închidere nu mai reîncarcă');
});
await test('softReload: închiderea pentru „poze similare” / altă vizualizare nu declanșează o reîncărcare care ar suprascrie rezultatul', async () => {
  for (const over of [{ sim: { id: 1 } }, { view: 'map' }, { mode: 'search' }]) {
    const r = makeReload({ open: true, ...over }); r.softReload(); r.state.open = false; r.lbReloadIfStale(); await tick();
    assert.deepEqual(r.loads, [], JSON.stringify(over));
  }
});

await test('softReload: cu poze selectate NU reîncarcă (ar goli selecția); arată butonul „reîncarcă”, și la închiderea lightbox-ului', async () => {
  const r = makeReload({ sel: new Set([1, 2]) });
  r.softReload(); assert.deepEqual(r.loads, []); assert.ok(r.pillCls.has('show'));
  const l = makeReload({ open: true, sel: new Set([3]) });
  l.softReload(); l.state.open = false; l.lbReloadIfStale(); await tick();
  assert.deepEqual(l.loads, [], 'nici după închidere, cât selecția e activă');
  assert.ok(l.pillCls.has('show'));
});

// ---------- toast-uri (core.js + viewer.js) ----------
const coreSrc = js('core.js');
const tStart = coreSrc.indexOf('let toastT'), tEnd = coreSrc.indexOf('function toastRelease');
assert.ok(tStart >= 0 && tEnd > tStart, 'nu găsesc blocul toast');
const toastCode = coreSrc.slice(tStart, coreSrc.indexOf('\n', tEnd));
const taStart = viewerSrc.indexOf('function toastAction'), taEnd = viewerSrc.indexOf('\n}\n', taStart) + 3;
assert.ok(taStart >= 0 && taEnd > taStart, 'nu găsesc toastAction');
const toastActCode = viewerSrc.slice(taStart, taEnd);
function makeToast() {
  const shown = [], timers = new Map(); let id = 0, text = '';
  const t = {
    set textContent(v) { text = v; shown.push(v); }, get textContent() { return text; },
    replaceChildren: (...n) => { text = n.map(x => x.text).join(''); shown.push(text); },
    classList: { add: () => {}, remove: () => {} },
  };
  const ctx = { $: () => t, el: (_, __, tx) => ({ text: tx || '', style: {} }), setTimeout: f => { timers.set(++id, f); return id; }, clearTimeout: i => timers.delete(i) };
  const api = run(toastCode + '\n' + toastActCode + '; return { toast, toastAction };', ctx);
  return { ...api, shown, fire: () => { const f = [...timers.values()][0]; timers.clear(); if (f) f(); } };
}
await test('toast: un mesaj nou nu înlocuiește „Anulează” cât timp e afișat; apare după el', () => {
  const k = makeToast();
  k.toastAction('3 mutate în coș', 'Anulează', () => {});
  k.toast('Scanare terminată.'); k.toast('Altceva', 2000);
  assert.deepEqual(k.shown, ['3 mutate în coșAnulează'], 'mesajul cu buton rămâne');
  k.fire();                                                  // expiră cele 10 s
  assert.equal(k.shown.at(-1), 'Scanare terminată.');
});
await test('toast: mesajele de progres (ms=0) din coadă se înlocuiesc; coada e plafonată', () => {
  const k = makeToast();
  k.toastAction('șters', 'Anulează', () => {});
  for (let i = 1; i <= 4; i++) k.toast('Încărcare ' + i + '/4…', 0);
  for (let i = 0; i < 10; i++) k.toast('m' + i);
  k.fire();
  assert.ok(!k.shown.includes('Încărcare 1/4…'), 'progresul vechi nu s-a păstrat');
  assert.equal(k.shown.at(-1), 'm5', 'coada păstrează cel mult 5: cele mai vechi cad');
});
await test('toast: fără mesaj cu buton, comportamentul e cel vechi (înlocuire imediată)', () => {
  const k = makeToast(); k.toast('a'); k.toast('b'); assert.deepEqual(k.shown, ['a', 'b']);
});

// ---------- scurtăturile din lightbox (viewer.js) ----------
const keySrc = js('viewer.js');
const kStart = keySrc.indexOf("document.addEventListener('keydown', e => {");
assert.ok(kStart >= 0, 'handlerul de taste nu mai e unde era');
const keyCode = keySrc.slice(kStart, keySrc.indexOf('\n});', kStart) + 4);
function makeKeys({ open = true, kind = 'image', keys = true, zoomed = false } = {}) {
  const calls = [], handlers = [];
  const spy = name => (...a) => calls.push([name, ...a]);
  const ctx = {
    document: { addEventListener: (t, f) => t === 'keydown' && handlers.push(f), activeElement: { tagName: 'BODY' }, querySelectorAll: () => [] },
    $: () => ({ classList: { contains: () => open } }),
    keysOn: () => keys, S: { items: [{ kind }], cur: 0 }, Z: { full: false, slideshow: { active: false } }, CMP: { active: false },
    PAN_KEYS: { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }, lbZoomed: () => zoomed,
    ...Object.fromEntries(['rotRotate', 'openLb', 'ssStop', 'lbToggleFull', 'lbToggleInfo', 'lbZoomBy', 'lbFit', 'lbZoomTo', 'ssToggle', 'cmpOpen', 'lbWake', 'lbPanBy'].map(k => [k, spy(k)])),
  };
  run(keyCode, ctx);
  assert.equal(handlers.length, 1);
  return { calls, press: (key, mods = {}) => handlers[0]({ key, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, preventDefault() {}, ...mods }) };
}
const did = (k, name) => k.calls.filter(c => c[0] === name);
await test('taste: Ctrl/Meta/Alt + tastă nu declanșează nimic în lightbox (Ctrl+R, Ctrl+F, Alt+←, Ctrl++ aparțin browserului)', () => {
  const k = makeKeys();
  for (const key of ['r', 'R', 'f', 'i', 'ArrowLeft', 'ArrowRight', '+', '-', '0', ' ', 'c']) {
    for (const mod of ['ctrlKey', 'metaKey', 'altKey']) k.press(key, { [mod]: true });
  }
  assert.deepEqual(k.calls, [], 'nicio acțiune');
});
await test('taste: fără modificatori funcționează ca înainte', () => {
  const k = makeKeys();
  k.press('ArrowRight'); k.press('ArrowLeft'); k.press('f'); k.press('i'); k.press('+');
  assert.deepEqual(did(k, 'openLb').map(c => c[1]), [1, -1]);
  assert.equal(did(k, 'lbToggleFull').length, 1); assert.equal(did(k, 'lbToggleInfo').length, 1); assert.equal(did(k, 'lbZoomBy').length, 1);
});
await test('taste: r = dreapta, Shift+R = stânga (cum promite ajutorul), indiferent de Caps Lock', () => {
  const k = makeKeys();
  k.press('r'); k.press('R', { shiftKey: true }); k.press('R'); /* Caps Lock fără Shift */ k.press('r', { shiftKey: true });
  assert.deepEqual(did(k, 'rotRotate').map(c => c[1]), [true, false, true, false]);
});
await test('taste (C21): cu scurtăturile cu o tastă dezactivate, literele/cifrele nu fac nimic, dar săgețile merg', () => {
  const k = makeKeys({ keys: false });
  for (const key of ['f', 'i', 'r', 'c', '+', '-', '0', '1']) k.press(key);
  assert.deepEqual(k.calls, [], 'nicio literă/cifră');
  k.press('ArrowRight'); assert.deepEqual(did(k, 'openLb').map(c => c[1]), [1]);
});
await test('taste (C19, 2.5.7): cu poza mărită săgețile mută imaginea (nu schimbă poza); la fit navighează; la video nu mută', () => {
  const z = makeKeys({ zoomed: true });
  z.press('ArrowRight'); z.press('ArrowUp');
  assert.deepEqual(did(z, 'lbPanBy'), [['lbPanBy', 1, 0], ['lbPanBy', 0, -1]]); assert.equal(did(z, 'openLb').length, 0);
  const f = makeKeys(); f.press('ArrowDown'); assert.equal(did(f, 'lbPanBy').length, 0);
  const v = makeKeys({ zoomed: true, kind: 'video' }); v.press('ArrowRight'); assert.equal(did(v, 'lbPanBy').length, 0); assert.equal(did(v, 'openLb').length, 1);
});
await test('taste: cu lightbox-ul închis tastele nu fac nimic', () => { const k = makeKeys({ open: false }); k.press('r'); k.press('ArrowRight'); assert.deepEqual(k.calls, []); });

// ---------- dialog.js (C20): ask() / askText() pe un DOM fals minimal ----------
class FEl {
  constructor(tag) { Object.assign(this, { tag, children: [], attrs: {}, l: {}, value: '', className: '', textContent: '', open: false, returnValue: '' }); }
  append(...c) { c.forEach(x => this.children.push(x)); }
  setAttribute(k, v) { this.attrs[k] = String(v); } getAttribute(k) { return this.attrs[k]; }
  addEventListener(t, f) { (this.l[t] ??= []).push(f); }
  fire(t, e = {}) { (this.l[t] || []).forEach(f => f({ type: t, preventDefault() {}, stopPropagation() {}, ...e })); }
  focus() { FEl.focused = this; } select() {} remove() { this.removed = true; }
  showModal() { this.open = true; }
  close(v) { if (!this.open) return; this.open = false; if (v !== undefined) this.returnValue = v; this.fire('close'); }
  all(pred, out = []) { this.children.forEach(c => { if (pred(c)) out.push(c); c.all(pred, out); }); return out; }
}
function makeAsk() {
  const body = new FEl('body'), document = { createElement: t => new FEl(t), body };
  const elCode = between(js('core.js'), 'function el(', '\nfunction ', 'el');
  const { ask, askText } = run(elCode + '\n' + js('dialog.js') + '; return { ask, askText };', { document });
  const dlg = () => body.children[body.children.length - 1];
  const pick = (d, tag, pred = () => true) => d.all(c => c.tag === tag && pred(c));
  return { ask, askText, dlg, body, pick, submit: d => pick(d, 'form')[0].fire('submit') };
}
await test('ask: confirmare -> true la OK, false la „Renunță” și la Esc; dialogul se scoate din pagină', async () => {
  const t = makeAsk();
  let p = t.ask({ body: 'Ștergi?\nSigur?' }), d = t.dlg(); assert.equal(d.open, true); t.submit(d); assert.equal(await p, true); assert.equal(d.removed, true);
  p = t.ask({ body: 'x' }); d = t.dlg(); t.pick(d, 'button', b => b.type === 'button')[0].onclick(); assert.equal(await p, false);
  p = t.ask({ body: 'x' }); d = t.dlg(); d.close(''); assert.equal(await p, false);     // Esc: returnValue gol
});
await test('ask: numele accesibil vine din titlu, altfel din corp, altfel din eticheta câmpului; „periculos” focalizează „Renunță”', async () => {
  const t = makeAsk();
  t.ask({ title: 'T', body: 'B' }); let d = t.dlg(); assert.match(d.attrs['aria-labelledby'], /^askT/); assert.match(d.attrs['aria-describedby'], /^askB/);
  t.ask({ body: 'B' }); d = t.dlg(); assert.match(d.attrs['aria-labelledby'], /^askB/);
  t.askText('Nume:'); d = t.dlg(); assert.match(d.attrs['aria-labelledby'], /^askF\d+_0l$/);
  t.ask({ body: 'B', danger: true }); d = t.dlg(); const [no, yes] = t.pick(d, 'button');
  assert.ok('autofocus' in no.attrs && !('autofocus' in yes.attrs), 'Enter nu șterge din greșeală');
  t.ask({ body: 'B' }); d = t.dlg(); assert.ok('autofocus' in t.pick(d, 'button')[1].attrs);
});
await test('ask: câmp gol -> eroare lângă câmp (role=alert, aria-invalid), dialogul rămâne deschis; apoi valoarea curățată', async () => {
  const t = makeAsk(); const p = t.askText('Numele albumului:', { value: '  ' }), d = t.dlg(), inp = t.pick(d, 'input')[0];
  t.submit(d); assert.equal(d.open, true); assert.equal(inp.attrs['aria-invalid'], 'true'); assert.equal(FEl.focused, inp);
  const err = t.pick(d, 'div', c => c.attrs.role === 'alert')[0]; assert.match(err.textContent, /Completează/);
  assert.ok(inp.attrs['aria-describedby'].includes(err.id));
  inp.value = '  Vacanță  '; t.submit(d); assert.equal(await p, 'Vacanță');
});
await test('ask: validate() blochează trimiterea; câmpurile opționale goale trec; parola nu se taie; anularea dă null', async () => {
  const t = makeAsk();
  let p = t.ask({ fields: [{ name: 'a', label: 'A', validate: v => (v.length < 4 ? 'Minim 4.' : '') }, { name: 'b', label: 'B', required: false, validate: () => 'nu se apelează pe gol' }] });
  let d = t.dlg(); const [a, b] = t.pick(d, 'input'); a.value = 'abc'; t.submit(d);
  assert.equal(d.open, true); assert.equal(t.pick(d, 'div', c => c.attrs.role === 'alert')[0].textContent, 'Minim 4.');
  a.value = 'abcd'; t.submit(d); assert.deepEqual(await p, { a: 'abcd', b: '' });
  p = t.ask({ fields: [{ name: 'pw', label: 'Parola', type: 'password' }] }); d = t.dlg(); t.pick(d, 'input')[0].value = ' sp '; t.submit(d); assert.deepEqual(await p, { pw: ' sp ' });
  p = t.askText('X'); d = t.dlg(); d.close('cancel'); assert.equal(await p, null);
});
await test('ask: cancel:null -> doar OK (înlocuiește alert)', () => {
  const t = makeAsk(); t.ask({ body: 'Info', cancel: null }); assert.deepEqual(t.pick(t.dlg(), 'button').map(b => b.type), ['submit']);
});
await test('fără confirm( / prompt( / alert( în web/js: toate trec prin ask()', () => {
  const bad = fs.readdirSync(path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'web', 'js')).filter(f => f.endsWith('.js') && f !== 'i18n-en.js')
    .filter(f => /(^|[^\w.])(confirm|prompt|alert)\(/.test(js(f).replace(/\/\/.*$/gm, '')));
  assert.deepEqual(bad, []);
});

// ---------- HTML: etichete și referințe ARIA (C9, C10) ----------
const webFile = f => fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'web', f), 'utf8');
for (const page of ['index.html', 'login.html']) {
  await test(`${page}: id-uri unice; fiecare for= și aria-describedby/labelledby/controls arată spre un element existent`, () => {
    const html = webFile(page), ids = [...html.matchAll(/\sid="([^"]+)"/g)].map(m => m[1]);
    assert.deepEqual(ids.filter((x, i) => ids.indexOf(x) !== i), [], 'id-uri duplicate');
    const refs = [...html.matchAll(/\sfor="([^"]+)"/g)].map(m => m[1]);
    for (const m of html.matchAll(/\saria-(?:describedby|labelledby|controls)="([^"]+)"/g)) refs.push(...m[1].split(/\s+/));
    assert.deepEqual(refs.filter(r => !ids.includes(r)), [], 'referințe fără țintă');
  });
}
await test('index.html: un singur h1, <nav> pentru navigare, skip link către #main care există', () => {
  const html = webFile('index.html');
  assert.equal((html.match(/<h1[\s>]/g) || []).length, 1);
  assert.ok(/<nav id="nav"/.test(html) && !/<aside/.test(html));
  assert.ok(/<a class="skip" href="#main">/.test(html) && /<main id="main" tabindex="-1">/.test(html));
});
await test('announce: același mesaj la rând se ignoră, rafalele se comasează, ultimul ajunge în #live', async () => {
  const live = { textContent: '' }, document = { getElementById: id => (id === 'live' ? live : null) };
  const { announce } = run(between(js('dialog.js'), 'let announceT', 'function pageTitle', 'announce') + '; return { announce };', { document });
  announce('A'); announce('B'); announce('B');
  await new Promise(r => setTimeout(r, 600)); assert.equal(live.textContent, 'B');
  live.textContent = ''; announce('B'); await new Promise(r => setTimeout(r, 600)); assert.equal(live.textContent, '', 'repetarea nu mai anunță');
  announce('C'); await new Promise(r => setTimeout(r, 600)); assert.equal(live.textContent, 'C');
});

// ---------- C17: plural românesc, mărimi și normalizarea pentru engleză ----------
const pluralCode = between(js('core.js'), 'const fmtSize', 'const fmtEta', 'plural');
const { poze, fisiere, fmtSize } = run(pluralCode + '; return { poze, fisiere, fmtSize };', { LOCALE: 'ro-RO' });
await test('plural: 1 poză · 0 și 2–19 poze · de la 20 „de poze”', () => {
  const got = [0, 1, 2, 5, 19, 20, 21, 100, 101, 119, 120, 1000].map(poze);
  assert.deepEqual(got, ['0 poze', '1 poză', '2 poze', '5 poze', '19 poze', '20 de poze', '21 de poze', '100 de poze', '101 poze', '119 poze', '120 de poze', '1.000 de poze']);
  assert.equal(fisiere(1), '1 fișier'); assert.equal(fisiere(3), '3 fișiere'); assert.equal(fisiere(25), '25 de fișiere');
});
await test('fmtSize: separator zecimal din limba curentă (1,50 GB în ro, 1.50 GB în en)', () => {
  assert.equal(fmtSize(1.5 * 1073741824), '1,50 GB'); assert.equal(fmtSize(2048), '2 KB');
  const en = run(pluralCode + '; return { fmtSize };', { LOCALE: 'en-GB' }).fmtSize;
  assert.equal(en(1.5 * 1073741824), '1.50 GB');
});
const trCode = between(js('i18n.js'), 'const tr = (() => {', 'if (LANG !== ', 'tr');
const trEn = run(trCode + '; return tr;', { LANG: 'en', I18N_EN: { '{} poze': '{1} photos', 'Alese: {} fișiere': 'Chosen: {1} files', '↑ {} poze noi — arată': '↑ {1} new photos — show', '↑ o poză nouă — arată': '↑ 1 new photo — show', 'Panou': 'Dashboard' } });
await test('tr(en): formele românești de plural ajung la forma corectă în engleză', () => {
  assert.equal(trEn('20 de poze'), '20 photos'); assert.equal(trEn('1 poză'), '1 photo'); assert.equal(trEn('5 poze'), '5 photos');
  assert.equal(trEn('21 de poze'), '21 photos'); assert.equal(trEn('11 poze'), '11 photos'); assert.equal(trEn('1.000 de poze'), '1.000 photos');
  assert.equal(trEn('Alese: 1 fișier'), 'Chosen: 1 file'); assert.equal(trEn('Alese: 12 fișiere'), 'Chosen: 12 files');
  assert.equal(trEn('↑ 30 de poze noi — arată'), '↑ 30 new photos — show'); assert.equal(trEn('↑ o poză nouă — arată'), '↑ 1 new photo — show');
  assert.equal(trEn('Panou'), 'Dashboard'); assert.equal(trEn('text fără intrare'), 'text fără intrare');
});

console.log(`\n${n} teste JS trecute`);
