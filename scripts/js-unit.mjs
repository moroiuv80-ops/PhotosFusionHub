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
function makeKeys({ open = true, kind = 'image' } = {}) {
  const calls = [], handlers = [];
  const spy = name => (...a) => calls.push([name, ...a]);
  const ctx = {
    document: { addEventListener: (t, f) => t === 'keydown' && handlers.push(f), activeElement: { tagName: 'BODY' }, querySelectorAll: () => [] },
    $: () => ({ classList: { contains: () => open } }),
    S: { items: [{ kind }], cur: 0 }, Z: { full: false, slideshow: { active: false } }, CMP: { active: false },
    ...Object.fromEntries(['rotRotate', 'openLb', 'ssStop', 'lbToggleFull', 'lbToggleInfo', 'lbZoomBy', 'lbFit', 'lbZoomTo', 'ssToggle', 'cmpOpen', 'lbWake'].map(k => [k, spy(k)])),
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
await test('taste: cu lightbox-ul închis tastele nu fac nimic', () => { const k = makeKeys({ open: false }); k.press('r'); k.press('ArrowRight'); assert.deepEqual(k.calls, []); });

console.log(`\n${n} teste JS trecute`);
