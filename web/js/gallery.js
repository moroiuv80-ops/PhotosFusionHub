// ---------- galerie „justificată" (rânduri ca în Immich) + randare doar a ferestrei vizibile ----------
// Fiecare poză își păstrează proporția (w/h din server); rândurile se umplu până la lățimea containerului. Doar rândurile din
// viewport (± câteva ecrane) au elemente DOM, poziționate absolut; #grid primește înălțimea totală. Merge la orice număr de poze.
const L = {
  on: false,          // layoutul justificat e activ (doar în vizualizarea „bibliotecă")
  rows: [],           // [{ from, to, top, h, partial }]  — `partial` = ultimul rând, nepotrivit încă la lățime
  width: 0,           // lățimea pentru care s-au calculat rândurile
  height: 0,          // înălțimea totală
  gap: 4,             // spațiu între plăci (px)
  target: 230,        // înălțimea țintă a unui rând (px) — „Mărime"
  buffer: 1.5,        // câte ecrane în plus se randează sus/jos
  from: -1, to: -1,   // intervalul de itemi randat acum
  raf: 0, resizeT: 0,
};
// proporția pozei, limitată ca panoramele/pozele foarte înalte să nu dea plăci absurde
const aspect = it => Math.min(3, Math.max(0.4, it.w > 0 && it.h > 0 ? it.w / it.h : 4 / 3));

// calculează rândurile pentru itemii încă neașezați (sau refăcute dacă s-a schimbat lățimea)
function layoutAppend() {
  const W = grid.clientWidth; if (!W) return;
  if (W !== L.width) { L.rows = []; L.width = W; }
  const items = S.items, n = items.length, gap = L.gap, T = L.target;
  while (L.rows.length && L.rows[L.rows.length - 1].partial) L.rows.pop();   // ultimul rând se reface când sosesc itemi noi
  const last = L.rows[L.rows.length - 1];
  let i = last ? last.to : 0, top = last ? last.top + last.h + gap : 0;
  while (i < n) {
    let j = i, sum = 0, full = false;
    while (j < n) {
      const ar = aspect(items[j]), next = sum + ar;
      if (j > i && next * T + (j - i) * gap > W) {            // rândul s-ar depăși: alegem cu sau fără poza j, după înălțimea mai apropiată de țintă
        const hExcl = (W - (j - i - 1) * gap) / sum, hIncl = (W - (j - i) * gap) / next;
        if (Math.abs(hIncl - T) < Math.abs(hExcl - T)) { sum = next; j++; }
        full = true; break;
      }
      sum = next; j++;
    }
    const cnt = j - i, h = full ? (W - (cnt - 1) * gap) / sum : T;   // ultimul rând rămâne la înălțimea țintă (nu se întinde)
    let x = 0;
    for (let k = i; k < j; k++) {                               // lățimi rotunjite cumulat, fără derivă la capătul rândului
      const it = items[k], w = aspect(it) * h, left = Math.round(x), right = full && k === j - 1 ? W : Math.round(x + w);
      it._x = left; it._y = Math.round(top); it._w = Math.max(1, right - left); it._h = Math.round(h); x += w + gap;
    }
    L.rows.push({ from: i, to: j, top, h, partial: !full });
    top += h + gap; i = j;
  }
  const lr = L.rows[L.rows.length - 1];
  L.height = lr ? Math.round(lr.top + lr.h) : 0; grid.style.height = L.height + 'px';
}

function placeTile(it) {
  const s = it._el.style; s.left = it._x + 'px'; s.top = it._y + 'px'; s.width = it._w + 'px'; s.height = it._h + 'px';
}

// scoate cardul din DOM și îi uită elementul: altfel, după ce parcurgi o bibliotecă de zeci de mii de poze, rămân tot atâtea noduri <img> detașate în memorie
function evictTile(it) { it._el.remove(); it._rendered = false; it._el = it._tg = it._heart = null; }

// aduce în DOM doar rândurile din fereastră și scoate restul
function renderWindow(force) {
  if (!L.on) return;
  const rows = L.rows;
  if (!rows.length) { for (let i = Math.max(L.from, 0); i < L.to; i++) { const it = S.items[i]; if (it && it._rendered) evictTile(it); } L.from = L.to = -1; return; }
  const vh = window.innerHeight, y = window.scrollY - (grid.getBoundingClientRect().top + window.scrollY), y0 = y - vh * L.buffer, y1 = y + vh * (1 + L.buffer);
  let lo = 0, hi = rows.length - 1;                              // primul rând care se termină sub y0
  while (lo < hi) { const m = (lo + hi) >> 1; rows[m].top + rows[m].h < y0 ? lo = m + 1 : hi = m; }
  let b = lo; while (b + 1 < rows.length && rows[b + 1].top <= y1) b++;
  const from = rows[lo].from, to = rows[b].to;
  if (!force && from === L.from && to === L.to) return;
  for (let i = Math.max(L.from, 0); i < L.to; i++) {            // scoate ce a ieșit din fereastră
    if (i >= from && i < to) continue;
    const it = S.items[i]; if (it && it._rendered) evictTile(it);
  }
  const frag = document.createDocumentFragment(), fresh = [];
  for (let i = from; i < to; i++) {
    const it = S.items[i]; if (!it) continue;
    if (!it._el) it._el = makeTile(it);
    placeTile(it);
    if (!it._rendered) { frag.appendChild(it._el); it._rendered = true; fresh.push(it); }
  }
  if (frag.childNodes.length) grid.appendChild(frag);
  L.from = from; L.to = to;
}

function layoutOn() { if (L.on) return; L.on = true; grid.classList.add('just'); }
// ștergere/schimbare de itemi existenți: refă tot layoutul
function layoutRelayout() { if (!L.on) return; L.rows = []; layoutAppend(); renderWindow(true); }
// itemi complet înlocuiți (căutare nouă, filtre): golește DOM-ul și starea
function layoutReset() { L.rows = []; L.height = 0; L.from = L.to = -1; L.width = 0; grid.replaceChildren(); grid.style.height = ''; }
// ieșire din vizualizarea „bibliotecă" (coș, evenimente, spațiu): grila CSS obișnuită
function layoutOff() { if (!L.on) return; L.on = false; layoutReset(); grid.classList.remove('just'); }

window.addEventListener('scroll', () => { if (!L.on || L.raf) return; L.raf = requestAnimationFrame(() => { L.raf = 0; renderWindow(false); }); }, { passive: true });
new ResizeObserver(() => {                                         // și când se ascunde/arată meniul lateral, nu doar la resize de fereastră
  if (!L.on || grid.clientWidth === L.width) return;
  clearTimeout(L.resizeT); L.resizeT = setTimeout(() => { layoutRelayout(); }, 100);
}).observe(grid);

// ---------- carduri ----------
function fillTags(it) {
  if (!it._tg || !it._rendered) return; // Card nu e randat
  it._tg.replaceChildren(...it.tags.map(t => el('span', '', '#' + t)), ...(it.ntags > 3 ? [el('span', '', '+' + (it.ntags - 3))] : []));
}
function fmtDur(sec) {
  sec = Math.max(0, Math.round(sec || 0)); const hh = Math.floor(sec / 3600), mm = Math.floor(sec % 3600 / 60), ss = sec % 60;
  return hh ? `${hh}:${String(mm).padStart(2, '0')}:${String(ss).padStart(2, '0')}` : `${mm}:${String(ss).padStart(2, '0')}`;
}
// descriere pentru cititoarele de ecran: „Fotografie din 12 iulie 2023: IMG_1234.jpg”
const altOf = it => {
  const d = it.taken ? new Date(it.taken * 1000).toLocaleDateString(LOCALE, { day: 'numeric', month: 'long', year: 'numeric' }) : '';
  return (it.kind === 'video' ? 'Videoclip' : 'Fotografie') + (d ? ' din ' + d : '') + ': ' + it.name;
};
function makeTile(it) {
  const c = el('div', 'card tile'), img = el('img');
  img.decoding = 'async'; img.alt = '';   // descrierea e pe card (aria-label), imaginea e decorativă
  if (S.base === 0 && it._virtualIndex < 8) { img.loading = 'eager'; img.fetchPriority = 'high'; } else img.loading = 'lazy';   // primul rând apare fără așteptare
  img.src = '/api/thumb/' + it.id; fadeIn(img); c.appendChild(img);
  if (it.stack > 1) { const b = el('div', 'stackbadge'); b.innerHTML = ic('layers', 12) + '<span>' + it.stack + '</span>'; b.title = tr('Stivă de ' + poze(it.stack)); c.appendChild(b); }
  if (it.kind === 'video') c.appendChild(el('div', 'vbadge', fmtDur(it.duration)));
  if (it.score !== undefined) { const b = el('div', 'score', Math.round(it.score * 100) + '%'); b.title = 'Similaritate cosine: ' + it.score.toFixed(4); c.appendChild(b); }
  const cap = el('div', 'cap'); cap.append(Object.assign(el('b', '', it.name), { translate: false }), el('span', '', it.date + (it.kind === 'video' ? ' · ' + fmtDur(it.duration) : ''))); c.appendChild(cap);
  const heart = el('button', 'heart' + (it.fav ? ' on' : '')); heart.innerHTML = ic('heart'); heart.title = 'Favorită'; heart.setAttribute('aria-label', 'Favorită'); heart.setAttribute('aria-pressed', String(!!it.fav));
  heart.onclick = e => { e.stopPropagation(); setFav([it], !it.fav); };
  const chk = el('div', 'chk'); chk.innerHTML = ic('check'); c.append(heart, chk);
  chk.title = 'Selectează'; chk.setAttribute('aria-hidden', 'true'); chk.style.cursor = 'pointer';   // doar pentru mouse; de la tastatură selectezi cu Space pe card
  const toggleSel = e => cardClick(it, { shiftKey: e.shiftKey, ctrlKey: true, preventDefault() {} });
  chk.onclick = e => { e.stopPropagation(); toggleSel(e); };   // bifa doar selectează, nu deschide poza
  c.onclick = e => cardClick(it, e); it._el = c; it._heart = heart; kbCard(c, altOf(it), toggleSel);
  if (S.sel.has(it.id)) { c.classList.add('sel'); c.setAttribute('aria-label', altOf(it) + ' — selectată'); }
  return c;
}
const filtParams = p => { if (S.stack) p.set('stack', S.stack.id); if (S.t0 !== null) { p.set('t0', S.t0); p.set('t1', S.t1); } if (S.folder) p.set('folder', S.folder.key); if (S.df) p.set('df', S.df); if (S.dt) p.set('dt', S.dt); if (S.tag) p.set('tag', S.tag); if (S.person) p.set('person', S.person.id); if (S.kind) p.set('kind', S.kind); if (S.coll && S.coll.type === 'fav') p.set('fav', 1); if (S.coll && S.coll.type === 'archive') p.set('archive', 1); if (S.coll && S.coll.type === 'album') p.set('album', S.coll.id); if (S.geo) { p.set('lat', S.geo.lat); p.set('lon', S.geo.lon); p.set('radius_km', S.geo.radius); } if (S.place) p.set(S.place.type === 'city' ? 'place' : 'country', S.place.key); return p; };
const refilter = () => S.view !== 'library' ? leaveView() : (S.mode === 'search' || S.q || S.sim) ? runSearch() : loadGallery(true);
function showEmpty(title, txt, btn, fn) {
  const e = $('#empty'); e.classList.toggle('show', !!title); $('#firstRun').hidden = true;
  if (!title) return; $('#emptyTitle').textContent = title; $('#emptyTxt').textContent = txt; announce(title);
  const b = $('#emptyBtn'); b.hidden = !btn; b.textContent = btn || ''; b.onclick = fn;
}

// ---------- „În această zi”: bandă cu pozele din aceeași zi, din anii trecuți (doar în biblioteca nefiltrată) ----------
async function memSync() {
  const box = $('#memories'), seq = ++S.mseq, hide = () => { box.hidden = true; box.classList.remove('pend'); }; hide();
  if (S.view !== 'library' || S.mode !== 'gallery' || S.coll || S.tag || S.person || S.kind || S.folder || S.df || S.dt || S.t0 !== null || S.sim || S.geo || S.place || S.q) return;
  let seen = false; try { seen = localStorage.getItem('pfh_mem') === '1'; } catch (e) {}
  if (seen) { box.replaceChildren(); box.classList.add('pend'); box.hidden = false; }   // data trecută a avut amintiri: rezervă locul, ca grila să nu sară în jos
  try {
    const r = await api('/api/memories'); if (seq !== S.mseq) return;
    try { localStorage.setItem('pfh_mem', r.length ? '1' : '0'); } catch (e) {}
    if (!r.length) return hide();
    box.replaceChildren(...r.map(m => {
      const b = el('button', 'mem'), img = el('img'); img.loading = 'lazy'; img.alt = ''; img.src = '/api/thumb/' + m.cover_id; fadeIn(img);
      b.append(img, el('span', '', tr('În această zi') + ' · ' + m.year + ' · ' + m.count));
      b.onclick = () => { S.df = S.dt = m.date; S.dlabel = m.date; loadColl(); refilter(); }; return b;
    }));
    box.classList.remove('pend'); box.hidden = false;
  } catch (e) { if (seq === S.mseq) hide(); }
}

// ---------- galerie (scroll infinit, paginare pe server) ----------
async function loadGallery(reset = false) {
  if (S.mode !== 'gallery' || S.view !== 'library') return;
  if (reset) {
    S.gseq++;
    S.items = []; S.base = 0;
    S.total = null;
    grid.replaceChildren();
    S.loading = false;
    S.seen = null;
    hidePill();
    clearSel();
    layoutReset(); // golește plăcile și layoutul
  }
  if (S.loading || (S.total !== null && S.base + S.items.length >= S.total)) return;
  S.loading = true; const seq = S.gseq;
  if (!S.items.length) skel(true);
  try {
    const p = filtParams(new URLSearchParams({ offset: S.base + S.items.length, limit: 60, sort: gSort() }));
    const r = await api('/api/photos?' + p);
    if (seq !== S.gseq) return;
    S.total = r.total; setViewCount(r.total);

    // Adaugă itemii la listă, apoi așază rândurile și randează fereastra vizibilă
    const startIdx = S.items.length;
    r.items.forEach((it, i) => { it._virtualIndex = startIdx + i; it._rendered = false; S.items.push(it); });
    if (startIdx === 0 && r.total) tlReserve();   // locul barei de cronologie, înainte de primul layout
    layoutOn(); layoutAppend(); renderWindow(true);
    if (startIdx === 0) { tlSync(); memSync(); }

    const filtered = S.tag || S.person || S.coll || S.folder || S.df || S.dt || S.geo || S.place;
    if (r.total === 0 && !filtered && !S.kind && !(S.st && S.st.indexed > 0)) { showEmpty('Bine ai venit în PhotosFusionHub', 'Trei pași și pozele tale apar aici. Totul rămâne pe acest calculator.'); $('#firstRun').hidden = false; frRender(); }
    else if (r.total === 0) showEmpty(filtered ? 'Nicio poză pentru filtrul ales' : 'Nicio fotografie indexată încă',
      filtered ? 'Schimbă eticheta, colecția, perioada sau locația.' : 'Adaugă folderul cu poze și pornește scanarea din Panou.', filtered ? null : 'Deschide Panou', openDash);
    else showEmpty('');
  } catch (e) { toast('Eroare: ' + e.message); } finally { if (seq === S.gseq) { S.loading = false; skel(false); } }
}
// Încarcă paginile până când indicele `idx` e în listă (pentru saltul din bara de cronologie). Cere câte 4 pagini de 200 în paralel și le adaugă în ordine.
// shortcut: încarcă TOATE paginile până la țintă (metadatele itemilor rămân în memorie); rapid la zeci de mii de poze, de trecut pe încărcare ancorată pe `offset` la biblioteci foarte mari.
async function loadUntil(idx) {
  if (S.mode !== 'gallery' || S.view !== 'library') return;
  for (let w = 0; S.loading && w < 100; w++) await new Promise(r => setTimeout(r, 50));    // așteaptă o încărcare în curs (scroll)
  const seq = S.gseq; S.loading = true;
  try {
    const need = Math.min(idx - S.base + 120, S.total === null ? Infinity : S.total - S.base), PAGE = 200;
    while (S.items.length < need) {
      const base = S.items.length, offs = []; for (let o = base; o < need && offs.length < 4; o += PAGE) offs.push(o);
      const rs = await Promise.all(offs.map(o => api('/api/photos?' + filtParams(new URLSearchParams({ offset: S.base + o, limit: PAGE, sort: gSort() })))));
      if (seq !== S.gseq) return;
      rs.forEach(r => { S.total = r.total; r.items.forEach((it, i) => { it._virtualIndex = S.items.length; it._rendered = false; S.items.push(it); }); });
      if (rs.every(r => !r.items.length)) break;
      layoutAppend();
    }
    renderWindow(true);
  } finally { if (seq === S.gseq) S.loading = false; }
}
// Salt departe (cronologie): în loc să descarce tot de la 0, repornește lista ancorat la `idx` (S.base = indicele global al primului item). Pozele de deasupra se încarcă la derulare în sus (loadUp).
async function loadAt(idx) {
  if (S.mode !== 'gallery' || S.view !== 'library') return;
  const seq = ++S.gseq; S.loading = true; S.items = []; S.base = Math.max(0, idx - 60); layoutReset();
  try {
    const r = await api('/api/photos?' + filtParams(new URLSearchParams({ offset: S.base, limit: 120, sort: gSort() })));
    if (seq !== S.gseq) return;
    S.total = r.total; r.items.forEach((it, i) => { it._virtualIndex = i; it._rendered = false; S.items.push(it); });
    layoutOn(); layoutAppend(); renderWindow(true);
  } finally { if (seq === S.gseq) S.loading = false; }
}
// Derulare în sus după un salt: adaugă pagina dinaintea lui S.base și păstrează poza ancoră pe loc pe ecran.
async function loadUp() {
  if (S.mode !== 'gallery' || S.view !== 'library' || S.base <= 0 || S.loading || !L.rows.length) return;
  const seq = S.gseq; S.loading = true;
  try {
    const n = Math.min(60, S.base), off = S.base - n;
    const r = await api('/api/photos?' + filtParams(new URLSearchParams({ offset: off, limit: n, sort: gSort() })));
    if (seq !== S.gseq) return;
    const gtop = grid.getBoundingClientRect().top + window.scrollY, anchor = S.items[tlCurrent() - S.base], ay = anchor ? gtop + anchor._y - window.scrollY : 0;
    S.items.forEach(it => { if (it._rendered) evictTile(it); });
    L.from = L.to = -1; S.items.unshift(...r.items); S.base = off;
    S.items.forEach((it, i) => { it._virtualIndex = i; if (!('_rendered' in it)) it._rendered = false; });
    L.rows = []; layoutAppend();
    if (anchor) window.scrollTo({ top: gtop + anchor._y - ay, behavior: 'auto' });
    renderWindow(true);
  } finally { if (seq === S.gseq) S.loading = false; }
}
window.addEventListener('scroll', () => { if (S.base > 0 && !S.loading && window.scrollY < 900) loadUp(); }, { passive: true });
let BOOTED = false;   // boot.js îl pune pe true la sfârșit: un callback venit între scripturi (înainte de boot.js) ar randa carduri fără kbCard și ar afișa «Eroare: kbCard is not defined»
new IntersectionObserver(e => { if (BOOTED && e[0].isIntersecting) (S.view === 'trash' ? trashLoad(false) : S.view === 'events' ? eventsLoad(false) : S.view === 'library' ? loadGallery() : 0); }, { rootMargin: '900px' }).observe($('#sentinel'));

// ---------- căutare ----------
let st; $('#q').addEventListener('input', () => { S.noNl = false; $('#btnClr').hidden = !$('#q').value; clearTimeout(st); st = setTimeout(runSearch, 500); });
$('#q').addEventListener('keydown', e => { if (e.key === 'Enter') { clearTimeout(st); runSearch(); } });
$('#btnSearch').onclick = runSearch;
$('#btnClr').onclick = () => { $('#q').value = ''; $('#btnClr').hidden = true; runSearch(); };
const SAMPLES = ['câine pe plajă', 'mountain landscape at sunset', 'apus de soare la mare', 'urban city at night', 'mâncare delicioasă', 'vara 2023 munte', 'portret copil', 'ieri', 'plajă luna trecută', 'ultimele 30 de zile'];
const getRecent = () => { try { return JSON.parse(localStorage.getItem('pfh_recent') || '[]'); } catch (e) { return []; } };
function addRecent(q) { try { localStorage.setItem('pfh_recent', JSON.stringify([q, ...getRecent().filter(x => x !== q)].slice(0, 8))); } catch (e) {} }
const hideSugg = () => $('#sugg').classList.remove('show');
function showSugg() {
  if ($('#q').value.trim()) return hideSugg();
  const mk = t => { const b = el('button', 'sg', t); b.onmousedown = e => e.preventDefault(); b.onclick = () => { $('#q').value = t; $('#btnClr').hidden = false; hideSugg(); runSearch(); }; return b; };
  const parts = [], rec = getRecent();
  if (rec.length) { const hd = el('div', 'sgh'), c = el('button', 'sgc', 'Șterge'); hd.append(el('span', '', 'Recente'), c); c.onmousedown = e => e.preventDefault();
    c.onclick = () => { try { localStorage.removeItem('pfh_recent'); } catch (e) {} showSugg(); }; parts.push(hd, ...rec.map(mk)); }
  parts.push(el('div', 'sgh', 'Încearcă'), ...SAMPLES.map(mk)); $('#sugg').replaceChildren(...parts); $('#sugg').classList.add('show');
}
$('#q').addEventListener('focus', showSugg); $('#q').addEventListener('input', showSugg);
// sugestiile se parcurg de la tastatură: ↓ din câmp intră în listă, ↑/↓ mută, Esc revine în câmp; se închid doar când focusul iese și din câmp, și din listă
$('#q').addEventListener('keydown', e => { if (e.key === 'ArrowDown' && $('#sugg').classList.contains('show')) { const f = $('#sugg button'); if (f) { e.preventDefault(); f.focus(); } } });
$('#sugg').addEventListener('keydown', e => {
  const items = [...$('#sugg').querySelectorAll('button')], i = items.indexOf(document.activeElement);
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); (items[i + (e.key === 'ArrowDown' ? 1 : -1)] || (e.key === 'ArrowUp' ? $('#q') : items[i])).focus(); }
  else if (e.key === 'Escape') { e.stopPropagation(); $('#q').focus(); hideSugg(); }   // focus() redeschide lista (showSugg), apoi o închidem; stopPropagation: scurtătura globală Esc ar scoate focusul din câmp
});
const suggOut = () => setTimeout(() => { const a = document.activeElement; if (a !== $('#q') && !$('#sugg').contains(a)) hideSugg(); }, 150);   // doar dacă focusul nu a revenit în câmp sau în listă
$('#q').addEventListener('blur', suggOut); $('#sugg').addEventListener('focusout', suggOut);
$('#sort').onchange = $('#k').onchange = runSearch;

async function runSearch() {
  const q = $('#q').value.trim(); S.q = q;
  if (S.view !== 'library') { leaveView(); return; }
  renderActive();                                          // butonul „Salvează", titlul și evidențierea căutării salvate depind și de text
  $('#simClear').hidden = !S.sim;
  if (!q && !S.sim) { S.mode = 'gallery'; $('#stats').classList.remove('show'); showEmpty(''); return loadGallery(true); }
  S.mode = 'search'; clearSel(); const seq = ++S.sseq;

  layoutReset(); layoutOn(); S.items = [];   // vechile poze nu mai trebuie așezate de ResizeObserver cât așteptăm răspunsul (poate dura secunde)
  skel(true);

  try {
    const p = filtParams(new URLSearchParams({ k: $('#k').value, sort: $('#sort').value })); if (S.noNl) p.set('nl', 0); p.set('video', S.video ? 1 : 0);
    let r;
    let url; if (S.sim) { if (q) p.set('q', q); url = `/api/similar/${S.sim.id}?` + p; } else { p.set('q', q); url = '/api/search?' + p; } r = await api(url);
    if (seq !== S.sseq) return;

    S.items = r.results;
    S.items.forEach((it, i) => { it._virtualIndex = i; it._rendered = false; });
    layoutReset(); layoutAppend(); renderWindow(true);   // layout curat: niciun rând rămas de la altceva
    tlSync(); memSync();

    $('#stats').classList.add('show');
    $('#statsTxt').textContent = S.sim ? `Poze similare cu „${S.sim.name}"${q ? ` și cu textul „${q}"` : ''} · ${r.ms} ms · poți scrie text în căutare ca să combini.`
      : `Interogare vectorizată local cu EmbeddingGemma 2 în ${r.ms} ms. Rezultate după similaritate cosine.`;
    $('#statsCnt').textContent = `Rezultate: ${poze(S.items.length)}`; setViewCount(S.items.length); if (q && !S.sim) addRecent(q);
    $('#nlIgnore').hidden = !r.parsed;
    if (r.parsed) $('#statsTxt').textContent = (r.parsed.clean ? `Căutare „${r.parsed.clean}" · ` : 'Doar perioada (fără potrivire semantică) · ') + `perioadă detectată în text: ${r.parsed.label} (aplicată ca filtru de dată)`;
    S.items.length ? showEmpty('') : showEmpty('Nicio fotografie găsită', 'Încearcă alt termen sau resetează filtrele.', 'Resetează căutarea', () => { S.place = null; S.person = null; S.tag = null; S.coll = null; S.sim = null; S.geo = null; $('#btnClr').click(); loadColl(); });
  } catch (e) { if (seq === S.sseq) { $('#stats').classList.add('show'); $('#statsTxt').textContent = e.message; $('#statsCnt').textContent = ''; } } finally { if (seq === S.sseq) skel(false); }
}
$('#simClear').onclick = () => { S.sim = null; runSearch(); };
$('#nlIgnore').onclick = () => { S.noNl = true; runSearch(); };

// filtru de locație
function nearHere(g) {
  const radius = 5; setGeo(+g.lat, +g.lon, radius, g.place || `${(+g.lat).toFixed(3)}, ${(+g.lon).toFixed(3)}`); closeLb(); window.scrollTo({ top: 0 });
}
// locația și colecția (Favorite / Arhivă / album) se înlocuiesc reciproc: un singur filtru principal
const clearLoc = () => { S.geo = null; S.place = null; };
const clearEvent = () => { S.t0 = S.t1 = null; S.tlabel = ''; };   // intervalul unui eveniment (din Events) nu se aplică peste un album / Arhivă / Favorite alese după el
function setGeo(lat, lon, radius, label, fromMap) {
  S.coll = null; loadColl();
  S.geo = { lat, lon, radius, label: `${label} · ${radius} km`, fromMap: !!fromMap };
  S.place = null;
  renderActive(); refilter(); navAfterPick();
}
// filtrare după localitate (din navigare sau din lightbox) sau țară; exclude filtrul pe coordonate
function setPlace(p) {
  S.place = p; S.geo = null; S.coll = null; loadColl();
  if ($('#lb').classList.contains('open')) closeLb();
  window.scrollTo({ top: 0 }); renderActive(); refilter(); navAfterPick();
}
function startSimilar(it) { closeLb(); S.sim = { id: it.id, name: it.name }; $('#q').value = ''; $('#btnClr').hidden = true; window.scrollTo({ top: 0 }); runSearch(); }

