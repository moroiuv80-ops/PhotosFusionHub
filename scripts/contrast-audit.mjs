// Audit de contrast în browser: culoarea efectivă a textului și a pictogramelor față de fundalul efectiv, în ambele teme,
// pe stările în care apar straturi peste fotografie (vizualizator, ecran complet, slideshow) și ferestre.
// Prinde ce nu poate prinde testul de tokeni din tests/api.rs: culori fixe pe fundaluri care depind de temă (și invers).
//
//   node scripts\contrast-audit.mjs http://127.0.0.1:8000 [light|dark|both]
//
// Cere un server pornit cu cel puțin o poză în bibliotecă (se deschide prima). Chrome/Edge headless prin protocolul DevTools,
// fără dependențe. Cod de ieșire 1 dacă găsește perechi sub prag (text 4,5:1; pictograme și simboluri 3:1).
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const url = process.argv[2] || 'http://127.0.0.1:8000';
const which = process.argv[3] || 'both';
const browser = [
  process.env.CHROME_PATH,
  'C:/Program Files/Google/Chrome/Application/chrome.exe',
  'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
  '/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser',
].find(p => p && existsSync(p));
if (!browser) { console.error('nu găsesc Chrome/Edge (setează CHROME_PATH)'); process.exit(2); }

const port = 9300 + Math.floor(Math.random() * 500);
const profile = mkdtempSync(join(tmpdir(), 'pfh-audit-'));
const chrome = spawn(browser, ['--headless=new', '--disable-gpu', `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, '--window-size=1440,900', 'about:blank'], { stdio: 'ignore' });
const sleep = ms => new Promise(r => setTimeout(r, ms));

async function connect() {
  for (let i = 0; i < 60; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      const page = list.find(t => t.type === 'page');
      if (page) return new WebSocket(page.webSocketDebuggerUrl);
    } catch { /* încă pornește */ }
    await sleep(250);
  }
  throw new Error('Chrome nu a pornit');
}

// Rulează în pagină: toate perechile culoare/fundal vizibile, cu pragul lor.
const AUDIT = `(() => {
  const parse = s => { const m = s.match(/rgba?\\(([^)]+)\\)/); if (!m) return null; const p = m[1].split(/[ ,\\/]+/).filter(Boolean).map(Number); return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 }; };
  const over = (top, bot) => { const a = top.a + bot.a * (1 - top.a); return a === 0 ? { r: 0, g: 0, b: 0, a: 0 } : { r: (top.r * top.a + bot.r * bot.a * (1 - top.a)) / a, g: (top.g * top.a + bot.g * bot.a * (1 - top.a)) / a, b: (top.b * top.a + bot.b * bot.a * (1 - top.a)) / a, a }; };
  const lum = c => { const f = v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }; return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b); };
  const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
  const bgOf = el => { const layers = []; for (let n = el; n; n = n.parentElement) { const c = parse(getComputedStyle(n).backgroundColor); if (c && c.a > 0) { layers.push(c); if (c.a >= 0.99) break; } } let acc = { r: 255, g: 255, b: 255, a: 1 }; for (let i = layers.length - 1; i >= 0; i--) acc = over(layers[i], acc); return acc; };
  const visible = el => { for (let n = el, op = 1; n; n = n.parentElement) { const s = getComputedStyle(n); if (s.display === 'none' || s.visibility === 'hidden' || n.hidden) return false; op *= parseFloat(s.opacity); if (op < 0.5) return false; } const r = el.getBoundingClientRect(); return r.width > 1 && r.height > 1 && r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth; };
  const path = el => { const p = []; for (let n = el; n && n !== document.body && p.length < 4; n = n.parentElement) p.unshift(n.tagName.toLowerCase() + (n.id ? '#' + n.id : '') + (typeof n.className === 'string' && n.className.trim() ? '.' + n.className.trim().split(/\\s+/).slice(0, 2).join('.') : '')); return p.join(' > '); };
  const out = [];
  for (const el of document.querySelectorAll('body *')) {
    if (!visible(el)) continue;
    const s = getComputedStyle(el), bg = bgOf(el);
    const own = [...el.childNodes].some(n => n.nodeType === 3 && n.textContent.trim());
    if (el instanceof SVGElement && !(el instanceof SVGSVGElement)) continue;
    if (el instanceof SVGSVGElement && el.querySelector('g, text, image')) continue;   // desen compus (arbore): se verifică textele lui, nu containerul
    if (el instanceof SVGSVGElement) {
      const c = parse(s.stroke !== 'none' ? s.stroke : s.fill) || parse(s.color); if (!c) continue;
      const fg = over({ ...c, a: c.a * parseFloat(s.strokeOpacity || 1) }, bg); const r = ratio(fg, bg);
      if (r < 3) out.push({ kind: 'pictogramă', path: path(el), ratio: +r.toFixed(2), need: 3, fg: s.stroke !== 'none' ? s.stroke : s.fill });
    } else if (own) {
      const c = parse(s.color); if (!c) continue;
      const fg = over(c, bg), r = ratio(fg, bg), glyph = el.textContent.trim().length <= 2, need = glyph ? 3 : 4.5;
      if (r < need) out.push({ kind: glyph ? 'simbol' : 'text', path: path(el), ratio: +r.toFixed(2), need, fg: s.color, text: el.textContent.trim().slice(0, 24) });
    }
  }
  return out;
})()`;

let ws, nextId = 1; const pending = new Map();
const send = (method, params = {}) => new Promise((res, rej) => { const id = nextId++; pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params })); });
const run = async (expr, wait = false) => { const r = await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: wait }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || 'eroare în pagină'); return r.result.value; };

const findings = [];
async function audit(theme, state) {
  await sleep(500);
  for (const f of await run(AUDIT)) findings.push({ theme, state, ...f });
}

async function themeRun(theme) {
  await send('Page.navigate', { url });
  await sleep(1500);
  await run(`localStorage.setItem('theme', '${theme}')`);
  await send('Page.navigate', { url });
  await sleep(3500);
  if ((await run(`document.documentElement.dataset.theme`)) !== theme) throw new Error('tema nu s-a aplicat');
  await audit(theme, 'galerie');
  if (!(await run(`!!document.querySelector('.card.tile, .card')`))) { console.error('biblioteca e goală: nu pot deschide vizualizatorul'); return; }
  await run(`document.querySelector('.card.tile, .card').click()`); await sleep(1800);
  await audit(theme, 'vizualizator');
  await run(`lbToggleFull(); document.querySelector('#lb').dispatchEvent(new PointerEvent('pointermove', { bubbles: true }))`); await sleep(500);
  await audit(theme, 'vizualizator pe tot ecranul');
  await run(`lbToggleInfo()`); await sleep(500);
  await audit(theme, 'ecran complet + detalii');
  await run(`document.querySelector('#ssSettings').click()`); await sleep(400);
  await audit(theme, 'ecran complet + setări slideshow');
  await run(`lbToggleFull(); closeLb()`); await sleep(500);
  await run(`enterPeople()`, true); await sleep(1500);
  if (await run(`!!document.querySelector('.pcard2')`)) {                // panoul „Persoane” și o fișă cu locații vizitate
    await audit(theme, 'persoane');
    await run(`openProfile(FAM.g.people.find(p => p.photos > 0).id)`, true); await sleep(1500);
    for (const k of ['date', 'places', 'rels']) { if (!(await run(`!!document.getElementById('ppt-${k}')`))) continue; await run(`document.getElementById('ppt-${k}').click()`); await sleep(700); await audit(theme, 'fișa persoanei · ' + k); }   // tab-urile ascunse nu se văd, deci se parcurg pe rând
    await run(`closeProfile()`); await sleep(300);
    await run(`openTree(null)`, true); await sleep(1500); await audit(theme, 'arbore genealogic'); await run(`closeTree()`); await sleep(300);
  }
  for (const [sel, name] of [['#btnDash', 'panou'], ['#btnHelp', 'ajutor']]) {
    await run(`document.querySelector('${sel}').click()`); await sleep(900);
    await audit(theme, name);
    await run(`document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))`); await sleep(400);
  }
}

try {
  ws = await connect();
  await new Promise(r => ws.addEventListener('open', r));
  ws.addEventListener('message', e => { const m = JSON.parse(e.data); const p = pending.get(m.id); if (p) { pending.delete(m.id); m.error ? p.rej(new Error(m.error.message)) : p.res(m.result); } });
  await send('Page.enable');
  for (const t of which === 'both' ? ['light', 'dark'] : [which]) await themeRun(t);
} finally {
  try { ws?.close(); } catch { /* deja închis */ }
  chrome.kill();
  await sleep(300);
  try { rmSync(profile, { recursive: true, force: true }); } catch { /* profil blocat: îl șterge sistemul */ }
}

const seen = new Set(), rows = [];
for (const f of findings) { const k = `${f.theme}|${f.state}|${f.path}`; if (!seen.has(k)) { seen.add(k); rows.push(f); } }
for (const f of rows) console.log(`[${f.theme}] ${f.state}: ${f.kind} ${f.ratio}:1 (<${f.need}) ${f.path} ${f.fg}${f.text ? ' «' + f.text + '»' : ''}`);
console.log(`\n${rows.length} constatări`);
process.exit(rows.length ? 1 : 0);
