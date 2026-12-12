// ---------- utilitare ----------
const $ = s => document.querySelector(s);
const P = {layers:'M12 3l9 5-9 5-9-5z M3 12l9 5 9-5 M3 16l9 5 9-5', pin:'M12 21s-7-6.2-7-11a7 7 0 0114 0c0 4.8-7 11-7 11z M12 12a2.5 2.5 0 100-5 2.5 2.5 0 000 5z', archive:'M3 4h18v4H3z M5 8v12h14V8 M10 12h4', calendar:'M4 6h16v14H4z M4 10h16 M8 3v4 M16 3v4', chart:'M4 20V10 M10 20V4 M16 20v-7 M22 20H2', star:'M12 3l2.6 5.6 6 .7-4.5 4.1 1.2 6L12 16.5 6.7 19.4l1.2-6L3.4 9.3l6-.7z', list:'M8 6h13 M8 12h13 M8 18h13 M3 6h.01 M3 12h.01 M3 18h.01', image:'M3 5h18v14H3z M3 16l5-5 4 4 3-3 6 6 M16 9h.01', plus:'M12 5v14 M5 12h14', video:'M3 6h13v12H3z M16 10l5-3v10l-5-3', tag:'M3 12l9-9h8v8l-9 9z M16 8h.01', zoomIn:'M11 4a7 7 0 100 14 7 7 0 000-14z M21 21l-4.3-4.3 M8 11h6 M11 8v6', zoomOut:'M11 4a7 7 0 100 14 7 7 0 000-14z M21 21l-4.3-4.3 M8 11h6', expand:'M4 9V4h5 M20 9V4h-5 M4 15v5h5 M20 15v5h-5', info:'M12 3a9 9 0 100 18 9 9 0 000-18z M12 11v5 M12 8h.01', heart:'M12 20s-7-4.4-7-10a4 4 0 017-2.6A4 4 0 0119 10c0 5.6-7 10-7 10z', copy:'M8 8h11v11H8z M5 16V5h11', check:'M5 12l5 5 9-10',
  users:'M16 21v-2a4 4 0 00-4-4H6a4 4 0 00-4 4v2 M9 11a4 4 0 100-8 4 4 0 000 8z M22 21v-2a4 4 0 00-3-3.87 M16 3.13a4 4 0 010 7.75',
  sparkles:'M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9z M19 16l.7 1.8L21.5 18.5l-1.8.7L19 21l-.7-1.8-1.8-.7 1.8-.7z',
  help:'M12 21a9 9 0 100-18 9 9 0 000 18z M9.5 9.5a2.5 2.5 0 114 2c-.9.6-1.5 1.1-1.5 2.2 M12 17h.01',
  upload:'M12 16V4 M7 9l5-5 5 5 M4 20h16', download:'M12 4v12 M7 11l5 5 5-5 M4 20h16',
  cpu:'M7 7h10v10H7z M9 2v3 M15 2v3 M9 19v3 M15 19v3 M2 9h3 M2 15h3 M19 9h3 M19 15h3',
  db:'M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3z M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6 M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3',
  sun:'M12 8a4 4 0 100 8 4 4 0 000-8z M12 2v2 M12 20v2 M4.9 4.9l1.4 1.4 M17.7 17.7l1.4 1.4 M2 12h2 M20 12h2 M4.9 19.1l1.4-1.4 M17.7 6.3l1.4-1.4',
  logout:'M9 21H5a2 2 0 01-2-2V5a2 2 0 012-2h4 M16 17l5-5-5-5 M21 12H9',
  moon:'M21 12.8A9 9 0 1111.2 3a7 7 0 009.8 9.8z', search:'M11 4a7 7 0 100 14 7 7 0 000-14z M21 21l-4.3-4.3',
  x:'M6 6l12 12 M18 6L6 18', left:'M15 5l-7 7 7 7', right:'M9 5l7 7-7 7',
  trash:'M4 7h16 M10 11v6 M14 11v6 M6 7l1 13h10l1-13 M9 7V4h6v3',
  folder:'M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z',
  refresh:'M20 11a8 8 0 00-14-4L4 9 M4 4v5h5 M4 13a8 8 0 0014 4l2-2 M20 20v-5h-5', stop:'M6 6h12v12H6z',
  imageoff:'M3 3l18 18 M10 5h9a2 2 0 012 2v9 M3 7v10a2 2 0 002 2h12 M3 16l5-5 3 3',
  bulb:'M9 18h6 M10 21h4 M12 3a6 6 0 00-4 10.5c.7.7 1 1.5 1 2.5h6c0-1 .3-1.8 1-2.5A6 6 0 0012 3z',
  hdd:'M3 13h18v6H3z M3 13l3-8h12l3 8 M7 16h.01', wand:'M15 4l5 5L9 20l-5-5z M14 5l5 5'};
const ic = (n, s) => `<svg class="i" viewBox="0 0 24 24"${s ? ` style="width:${s}px;height:${s}px"` : ''}><path d="${P[n]}"/></svg>`;
const put = (id, n, s) => { $('#' + id).innerHTML = ic(n, s); };
[['icUp','upload'],['icCpu','cpu'],['icHelp','help',18],['icCpu2','cpu',20],['icWand','wand',20],['icClr','x'],['icSearch','search'],
 ['icX1','x',20],['icX2','x',20],['icFolderS','folder'],['icStop','stop'],['icRef','refresh'],['icHdd','hdd'],['icL','left'],['icR','right'],['icSp2','sparkles'],
 ['icTr','trash'],['icZm','zoomOut',18],['icZp','zoomIn',18],['icFs','expand',18],['icIn','info',18],['icMenu','list',18],['icX8','x',20],['icX4','x',20],['icX5','x',20],['icX9','x',20],['icX11','x',20],['icX12','x',20],['icOut','logout',18],['icX6','x',20],['icDl','download'],['icEmpty','imageoff',30]].forEach(a => put(...a));

// Erori de rețea/HTTP cu mesaje clare. `status` 0 = serverul nu a răspuns; 401 = sesiune expirată.
const HTTP_MSG = { 429: 'Prea multe cereri; încearcă din nou peste puțin.', 503: 'Serverul nu e gata încă; încearcă din nou.' };
let sessionLost = false;
function unsavedWork() { try { return !!FAM.dirty; } catch (e) { return false; } }   // FAM e definit în family.js, încărcat după acest fișier
async function api(url, opt) {
  let r;
  try { r = await fetch(url, { ...(opt || {}), headers: { 'X-PFH': '1', ...((opt && opt.headers) || {}) } }); }
  catch (e) { const er = new Error('Serverul nu răspunde. Verifică rețeaua și încearcă din nou.'); er.status = 0; throw er; }
  let d = null;
  try { d = await r.json(); } catch (e) {}
  if (r.status === 401) {   // sesiune expirată (inactivitate) sau închisă; cu modificări nesalvate nu te scoatem fără avertisment
    if (!unsavedWork()) location.replace('/login');
    else if (!sessionLost) { sessionLost = true; toast('Sesiunea a expirat. Modificările nesalvate din fișă se pierd la reautentificare: copiază-le, apoi reîncarcă pagina.', 0); }
  }
  if (!r.ok) { const e = new Error((d && d.detail) || HTTP_MSG[r.status] || r.statusText || `Eroare HTTP ${r.status}`); e.status = r.status; throw e; }
  return d;
}
function el(tag, cls, text) { const e = document.createElement(tag); if (cls) e.className = cls; if (text !== undefined) e.textContent = text; return e; }
// Un mesaj nou nu mai înlocuiește un mesaj cu buton („Anulează” după ștergere, 10 s): așteaptă la coadă până expiră sau e apăsat.
// Mesajele de progres (ms = 0) se înlocuiesc între ele: în coadă rămâne doar ultimul.
let toastT, toastHold = false; const toastQ = [];
function toastShow(msg, ms) { const t = $('#toast'); t.textContent = msg; t.classList.add('show'); clearTimeout(toastT); if (ms) toastT = setTimeout(() => t.classList.remove('show'), ms); }
function toast(msg, ms = 3500) {
  if (!toastHold) { toastShow(msg, ms); return; }
  if (ms === 0) { const i = toastQ.findIndex(q => q[1] === 0); if (i >= 0) toastQ.splice(i, 1); }
  toastQ.push([msg, ms]); if (toastQ.length > 5) toastQ.shift();
}
function toastRelease() { toastHold = false; const n = toastQ.shift(); if (n) toast(n[0], n[1]); }
// eroare neprinsă dintr-un buton (fetch fără try/catch): apare ca mesaj, nu rămâne tăcută în consolă
window.addEventListener("unhandledrejection", e => { const m = e.reason && e.reason.message; if (m) { e.preventDefault(); toast(m, 5000); } });
const fmtSize = b => {
  const f = (x, u) => x.toLocaleString(LOCALE, { minimumFractionDigits: 2, maximumFractionDigits: 2 }) + ' ' + u;   // „1,50 GB” în română, „1.50 GB” în engleză
  return b > 1073741824 ? f(b / 1073741824, 'GB') : b > 1048576 ? f(b / 1048576, 'MB') : Math.max(1, Math.round(b / 1024)) + ' KB';
};
// Plural românesc (româna e textul-sursă; i18n.js îl normalizează pentru engleză): 1 poză · 0 și 2–19 poze · de la 20 „de poze”
// bară de progres: lățimea + valoarea pentru cititoarele de ecran (părintele .prog are role=progressbar)
const setBar = (i, pct) => { i.style.width = pct + '%'; i.parentNode.setAttribute('aria-valuenow', Math.round(pct)); };
// scurtături cu o singură tastă (WCAG 2.1.4): se pot dezactiva din fereastra „Scurtături de tastatură”
const keysOn = () => { try { return localStorage.getItem('pfh_keys') !== 'off'; } catch (e) { return true; } };
const PLR = new Intl.PluralRules('ro');
const nr = (n, one, many) => { const c = PLR.select(n); return Number(n).toLocaleString(LOCALE) + ' ' + (c === 'one' ? one : c === 'few' ? many : 'de ' + many); };
const poze = n => nr(n, 'poză', 'poze'), fisiere = n => nr(n, 'fișier', 'fișiere');
const fmtEta = s => s == null ? '—' : s >= 3600 ? `${Math.floor(s / 3600)}h ${Math.floor(s % 3600 / 60)}m` : s >= 60 ? `${Math.floor(s / 60)}m ${s % 60}s` : s + 's';

// ---------- temă ----------
const SYSLIGHT = matchMedia('(prefers-color-scheme: light)');
const storedTheme = () => { try { return localStorage.getItem('theme'); } catch (e) { return null; } };
let themeReady = false;
function setTheme(t, persist) {                    // se salvează DOAR alegerea ta; fără ea, tema urmează sistemul
  const apply = () => {
    document.documentElement.dataset.theme = t;
    const m = document.querySelector('meta[name=theme-color]'); if (m) m.content = t === 'dark' ? '#0f172a' : '#f1f5f9';
    if (persist) { try { localStorage.setItem('theme', t); } catch (e) {} }
  };
  // după prima aplicare, schimbarea temei se face cu încrucișare (View Transitions), dacă browserul o știe și nu ai cerut mișcare redusă
  if (themeReady && document.startViewTransition && !matchMedia('(prefers-reduced-motion: reduce)').matches && document.documentElement.dataset.theme !== t) document.startViewTransition(apply);
  else apply();
  themeReady = true;
}
// imagine care apare cu fade când s-a încărcat (apelată DUPĂ ce i-ai pus src); una deja în cache nu clipește
function fadeIn(img) {
  if (img.complete && img.naturalWidth) return img;
  img.classList.add('fade');
  const done = () => img.classList.add('ld');
  img.addEventListener('load', done, { once: true }); img.addEventListener('error', done, { once: true });
  return img;
}
// „Se încarcă…” cu spinner; textul trece prin același dicționar ca restul interfeței
const loadingNode = txt => { const d = el('div', 'sub loading'); d.append(el('i', 'spin'), el('span', '', txt)); return d; };
// bara de sus capătă umbră după ce derulezi
window.addEventListener('scroll', () => { const h = document.querySelector('header'); if (h) h.classList.toggle('scrolled', window.scrollY > 4); }, { passive: true });
setTheme(storedTheme() || (SYSLIGHT.matches ? 'light' : 'dark'));
SYSLIGHT.addEventListener('change', e => { if (!storedTheme()) setTheme(e.matches ? 'light' : 'dark'); });
function themeChoice() { return storedTheme() || 'system'; }            // 'light' | 'dark' | 'system'
function chooseTheme(c) {
  if (c === 'system') { try { localStorage.removeItem('theme'); } catch (e) {} setTheme(SYSLIGHT.matches ? 'light' : 'dark'); }
  else setTheme(c, true);
}

// ---------- stare ----------
// Starea aplicației e un singur obiect global `S` (plus obiecte mici pe zone: TR coș, IMP import, DUP duplicate, EV evenimente, SAVED căutări salvate,
// NAV navigare, Z zoom, CMP comparare). Nu există reactivitate: cine schimbă S cheamă explicit randarea (renderActive / refilter / loadGallery(true)).
// S.view   : library | trash | events | space      S.mode : gallery | search
// S.items  : pozele afișate acum, începând de la indicele global S.base (încărcare ancorată după un salt pe cronologie) (S.total = câte sunt în total pe server)   S.cur : indexul pozei deschise în lightbox
// filtre   : tag, kind, video, coll {type:fav|album,id,name}, folder, df/dt (+dlabel), t0/t1 (+tlabel, din evenimente), geo {lat,lon,radius,label}
// căutare  : q, sim {id,name} (poze similare), noNl (ignoră perioada din text)
// selecție : selMode, sel (Set de id), lastSel (pentru Shift+click)
// gseq/sseq: numere de secvență; un răspuns cu număr vechi se ignoră (galerie / căutare)
// st       : ultimul răspuns de la /api/status; seen/lastAuto/wasRunning: galeria live din timpul indexării
const S = { view: 'library', mode: 'gallery', items: [], base: 0, total: null, tag: null, stack: null, kind: null, video: false, coll: null, sim: null, geo: null, person: null, folder: null, df: '', dt: '', dlabel: '', t0: null, t1: null, tlabel: '', noNl: false, albums: [], selMode: false, sel: new Set(), lastSel: null, q: '', loading: false, gseq: 0, mseq: 0, sseq: 0, cur: -1, st: null, wasRunning: false, seen: null, lastAuto: 0 };
try { S.video = localStorage.getItem('pfh_video') === '1'; } catch (e) {}
const grid = $('#grid');
const gSort = () => { const v = $('#sort').value; return v === 'similarity' ? 'date-desc' : v; };


// ---------- schelet de încărcare (apare doar dacă răspunsul întârzie > 150 ms, ca să nu licărească la răspunsuri rapide) ----------
let skelT;
function skel(on) {
  clearTimeout(skelT);
  const s = $('#skel');
  if (!on) { s.hidden = true; return; }
  skelT = setTimeout(() => {
    if (!s.childElementCount) s.append(...Array.from({ length: 12 }, (_, i) => { const t = document.createElement('i'); t.style.width = [190, 260, 150, 220, 300, 170][i % 6] + 'px'; return t; }));
    s.hidden = false;
  }, 150);
}
