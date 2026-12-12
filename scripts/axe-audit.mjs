// Audit de accesibilitate cu axe-core (reguli WCAG 2.x A/AA + bune practici) pe stările principale ale interfeței, în ambele teme.
//   node scripts/axe-audit.mjs            # pornește singur un server de test (target/debug/pfh) cu 3 poze generate; PFH_BIN schimbă binarul
//   node scripts/axe-audit.mjs --url http://127.0.0.1:8000   # pe un server deja pornit (cu poze în bibliotecă)
// axe-core se instalează o dată în scripts/.axe (ignorat de git, versiune fixată). Fără rețea și fără instalare existentă: ieșire 0 cu avertisment
// (SKIP), ca să nu blocheze un build offline; cu AXE_REQUIRED=1 lipsa lui e eroare. Cod de ieșire 1 dacă apare o încălcare care nu e în ALLOW.
// Complementar cu contrast-audit.mjs (contrast pe straturi peste fotografie) și cu testele de structură din js-unit.mjs.
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';

const AXE_VERSION = '4.14.1';
const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const axeDir = join(root, 'scripts', '.axe');
const axeJs = join(axeDir, 'node_modules', 'axe-core', 'axe.min.js');
const sleep = ms => new Promise(r => setTimeout(r, ms));
const argUrl = process.argv.includes('--url') ? process.argv[process.argv.indexOf('--url') + 1] : null;

// Excepții cunoscute, fiecare cu motiv; `id` = regula axe, `target` = potrivire pe selectorul nodului (substring). Gol = fără excepții.
const ALLOW = [
  // { id: 'regula', target: '#element', why: 'motiv' },
];

function ensureAxe() {
  if (existsSync(axeJs)) return true;
  console.log(`axe-core ${AXE_VERSION}: se instalează în scripts/.axe …`);
  mkdirSync(axeDir, { recursive: true });
  writeFileSync(join(axeDir, 'package.json'), '{"private":true}\n');
  const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
  const r = spawnSync(npm, ['install', `axe-core@${AXE_VERSION}`, '--no-audit', '--no-fund', '--ignore-scripts', '--prefix', axeDir], { stdio: 'inherit', shell: process.platform === 'win32' });
  return r.status === 0 && existsSync(axeJs);
}
if (!ensureAxe()) {
  const msg = 'axe-core nu e disponibil (fără rețea sau instalare eșuată)';
  if (process.env.AXE_REQUIRED === '1') { console.error('EROARE: ' + msg); process.exit(1); }
  console.log('SKIP: ' + msg + '. Rulează din nou cu rețea.'); process.exit(0);
}
const axeSource = readFileSync(axeJs, 'utf8');

const browser = [process.env.CHROME_PATH, 'C:/Program Files/Google/Chrome/Application/chrome.exe', 'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', '/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser'].find(p => p && existsSync(p));
if (!browser) { console.error('nu găsesc Chrome/Edge (setează CHROME_PATH)'); process.exit(2); }

// ---------- poze de test (PNG generate, fără dependențe) ----------
const crcT = Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
const crc = b => { let c = 0xffffffff; for (const x of b) c = crcT[(c ^ x) & 255] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
const chunk = (t, d) => { const b = Buffer.concat([Buffer.from(t), d]), o = Buffer.alloc(4); o.writeUInt32BE(d.length); const c = Buffer.alloc(4); c.writeUInt32BE(crc(b)); return Buffer.concat([o, b, c]); };
function png(w, h, seed) {
  const raw = Buffer.alloc((w * 3 + 1) * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { const i = y * (w * 3 + 1) + 1 + x * 3; raw[i] = (x * 4 + seed * 60) & 255; raw[i + 1] = (y * 5) & 255; raw[i + 2] = (seed * 90 + x + y) & 255; }
  const ih = Buffer.alloc(13); ih.writeUInt32BE(w, 0); ih.writeUInt32BE(h, 4); ih[8] = 8; ih[9] = 2;
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', ih), chunk('IDAT', zlib.deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
}

// ---------- server de test ----------
const tmp = mkdtempSync(join(tmpdir(), 'pfh-axe-'));
const procs = [];
async function startServer(port, extraEnv = {}, photos = true) {
  const bin = process.env.PFH_BIN || join(root, 'target', 'debug', process.platform === 'win32' ? 'pfh.exe' : 'pfh');
  if (!existsSync(bin)) throw new Error(`nu găsesc ${bin}: rulează cargo build`);
  const dir = join(tmp, 'srv' + port); mkdirSync(join(dir, 'data'), { recursive: true }); mkdirSync(join(dir, 'photos'), { recursive: true });
  if (photos) for (let i = 0; i < 3; i++) writeFileSync(join(dir, 'photos', `poza${i + 1}.png`), png(96, 64, i));
  const p = spawn(bin, [], { env: { ...process.env, DATA_DIR: join(dir, 'data'), PHOTOS_DIR: join(dir, 'photos'), PORT: String(port), LAN_ACCESS: '0', TLS_AUTO: '0', ...extraEnv }, stdio: 'ignore' });
  procs.push(p);
  for (let i = 0; i < 60; i++) { try { await fetch(`http://127.0.0.1:${port}/manifest.webmanifest`); return; } catch { await sleep(500); } }
  throw new Error('serverul de test nu a pornit');
}

// ---------- Chrome prin DevTools ----------
const cdpPort = 9800 + Math.floor(Math.random() * 150);
const chrome = spawn(browser, ['--headless=new', '--disable-gpu', `--remote-debugging-port=${cdpPort}`, `--user-data-dir=${join(tmp, 'profile')}`, '--window-size=1440,900', '--lang=ro', 'about:blank'], { stdio: 'ignore' });
procs.push(chrome);
let ws, nextId = 0; const pend = new Map();
async function connect() {
  for (let i = 0; i < 60; i++) {
    try { const page = (await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json()).find(t => t.type === 'page'); if (page) { ws = new WebSocket(page.webSocketDebuggerUrl); await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; }); break; } } catch { /* pornește */ }
    await sleep(250);
  }
  if (!ws) throw new Error('Chrome nu a pornit');
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend.has(d.id)) { pend.get(d.id)(d); pend.delete(d.id); } };
}
const send = (method, params = {}) => new Promise(r => { const id = ++nextId; pend.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
const ev = async (expr, awaitPromise = true) => { const r = (await send('Runtime.evaluate', { expression: expr, awaitPromise, returnByValue: true })).result; if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text); return r.result.value; };
const goto = async url => { await send('Page.navigate', { url }); await sleep(2500); await ev(axeSource, false); };

// ---------- rulare axe pe starea curentă ----------
let audits = 0;
const results = []; // { stare, tema, id, impact, help, nodes: [{target, html}] }
async function audit(stare, tema) {
  audits++;
  const r = await ev(`axe.run(document, { runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa', 'best-practice'] }, resultTypes: ['violations'] })
    .then(r => JSON.stringify(r.violations.map(v => ({ id: v.id, impact: v.impact, help: v.help, nodes: v.nodes.map(n => ({ target: n.target.join(' '), html: n.html.slice(0, 110) })) }))))`);
  for (const v of JSON.parse(r)) {
    const nodes = v.nodes.filter(n => !ALLOW.some(a => a.id === v.id && n.target.includes(a.target)));
    if (nodes.length) results.push({ stare, tema, ...v, nodes });
  }
}
const closeAll = () => ev(`document.querySelectorAll('.overlay.open').forEach(o => o.classList.remove('open')); document.activeElement && document.activeElement.blur && document.activeElement.blur(); 0`);

// autotest: un <img> fără alt TREBUIE să fie prins, altfel „nicio încălcare” ar putea însemna doar că axe nu a rulat
async function selfTest() {
  const n = await ev(`(() => { const i = document.createElement('img'); i.src = 'data:image/gif;base64,R0lGODlhAQABAAAAACw='; document.body.append(i); return axe.run(document, { runOnly: ['image-alt'] }).then(r => { i.remove(); return r.violations.length; }); })()`);
  if (n !== 1) throw new Error('autotestul axe a eșuat: un <img> fără alt nu a fost prins');
}

async function appStates(url) {
  await goto(url); await selfTest();
  await ev(`fetch('/api/scan', { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-PFH': '1' }, body: '{}' }).then(r => r.status)`);
  for (let i = 0; i < 30 && !(await ev(`document.querySelectorAll('.card.tile').length >= 3`)); i++) { await sleep(1000); await goto(url); }
  if (!(await ev(`document.querySelectorAll('.card.tile').length >= 3`))) throw new Error('pozele de test nu au apărut în galerie');
  for (const tema of ['dark', 'light']) {
    await ev(`setTheme('${tema}', false); 0`); await sleep(500);
    await audit('bibliotecă', tema);
    await ev(`$('#btnHelp').click(); 0`); await sleep(300); await audit('ajutor', tema); await closeAll();
    await ev(`$('#btnDash').click(); 0`); await sleep(600);
    for (const t of await ev(`[...document.querySelectorAll('#dashTabs [role=tab]:not([hidden])')].map(b => b.id)`)) {
      await ev(`document.getElementById('${t}').click(); 0`); await sleep(300); await audit('panou › ' + t, tema);
    }
    await closeAll();
    await ev(`openProf(); 0`); await sleep(300); await audit('profil', tema); await closeAll();
    await ev(`impOpen(); 0`); await sleep(300); await audit('import', tema); await closeAll();
    await ev(`openLb(0); 0`); await sleep(900); await audit('vizualizator', tema); await ev(`closeLb(); 0`); await sleep(300);
    await ev(`enterPeople(); 0`); await sleep(700); await audit('persoane', tema); await ev(`setView('library'); refilter(); 0`); await sleep(600);
    await ev(`enterTrash(); 0`); await sleep(600); await audit('coș', tema); await ev(`setView('library'); refilter(); 0`); await sleep(600);
    await ev(`enterMap(); 0`); await sleep(1500); await audit('hartă', tema); await ev(`setView('library'); refilter(); 0`); await sleep(600);
  }
}

let exit = 0;
try {
  await connect(); await send('Page.enable'); await send('Runtime.enable');
  if (argUrl) { await appStates(argUrl); } else {
    await startServer(8201); await appStates('http://127.0.0.1:8201/');
    await startServer(8202, { LAN_ACCESS: '1', LOCAL_AUTO_ADMIN: '0', ACCESS_PASSWORD: 'parola-de-test-1234' });   // fără admin local: „/” servește pagina de login; LAN_ACCESS explicit, altfel pe un mediu fără .env răspunde cu JSON de refuz
    await startServer(8203, {}, false);   // bibliotecă goală: ghidul de prima rulare
    for (const tema of ['dark', 'light']) { await goto('http://127.0.0.1:8203/'); await ev(`setTheme('${tema}', false); 0`); await sleep(1500); await audit('prima rulare', tema); }
    for (const tema of ['dark', 'light']) { await goto('http://127.0.0.1:8202/'); await ev(`document.documentElement.dataset.theme = '${tema}'; 0`); await sleep(300); await audit('login', tema); }
  }
} catch (e) { console.error('EROARE: ' + e.message); exit = 2; }
finally { for (const p of procs) try { p.kill(); } catch { /* deja oprit */ } await sleep(600); try { rmSync(tmp, { recursive: true, force: true }); } catch { /* fișiere încă blocate */ } }

if (exit === 0) {
  // aceeași problemă pe mai multe stări/teme se afișează o singură dată, cu lista stărilor
  const by = new Map();
  for (const r of results) for (const n of r.nodes) { const k = r.id + '|' + n.target; const e = by.get(k) || { id: r.id, impact: r.impact, help: r.help, target: n.target, html: n.html, stari: new Set() }; e.stari.add(`${r.stare} (${r.tema})`); by.set(k, e); }
  for (const e of by.values()) console.log(`✗ [${e.impact}] ${e.id}: ${e.help}\n    ${e.target}\n    ${e.html}\n    în: ${[...e.stari].slice(0, 4).join(', ')}${e.stari.size > 4 ? ` … (+${e.stari.size - 4})` : ''}`);
  console.log(by.size ? `\naxe: ${by.size} probleme distincte (${audits} audituri)` : `axe: nicio încălcare (WCAG 2.x A/AA + bune practici) în ${audits} audituri (stări × teme), autotest ok`);
  if (by.size) exit = 1;
}
process.exit(exit);
