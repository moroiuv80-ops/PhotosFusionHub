// ---------- duplicate și asemănătoare ----------
const DUP = { tab: 'exact', offset: 0, total: 0, changed: false, wasRunning: false };
function dupOpen() { $('#dup').classList.add('open'); DUP.changed = false; dupTab('exact'); }
function dupClose() { $('#dup').classList.remove('open'); if (DUP.changed) { loadColl(); refreshStatus(); if (S.mode === 'gallery') loadGallery(true); } }
$('#dupClose').onclick = dupClose; $('#dup').addEventListener('click', e => { if (e.target.id === 'dup') dupClose(); });
$('#dupTabExact').onclick = () => dupTab('exact'); $('#dupTabNear').onclick = () => dupTab('near');
$('#dupThr').oninput = () => { $('#dupThrV').textContent = (+$('#dupThr').value).toFixed(2); };
$('#dupMore').onclick = () => dupLoad(false);
$('#dupScan').onclick = async () => { try { await impPost('/api/duplicates/scan', { threshold: +$('#dupThr').value }); DUP.wasRunning = true; $('#dupList').replaceChildren(); $('#dupMore').hidden = true; refreshDup(); } catch (e) { toast(e.message, 5000); } };
$('#dupCancel').onclick = () => impPost('/api/duplicates/cancel');
async function dupTab(tab) {
  DUP.tab = tab; DUP.offset = 0; $('#dupList').replaceChildren(); $('#dupMore').hidden = true;
  $('#dupTabExact').classList.toggle('on', tab === 'exact'); $('#dupTabNear').classList.toggle('on', tab === 'near');
  $('#dupNearCtl').hidden = tab !== 'near'; $('#dupExactInfo').hidden = tab !== 'exact';
  if (tab === 'near') { const s = await refreshDup(); if (!s || !s.finished) return; }
  dupLoad(true);
}
async function refreshDup() {
  let s; try { s = await api('/api/duplicates/status'); } catch (e) { return null; }
  if (DUP.tab !== 'near') return s;
  setBar($('#dupBar'), s.total ? Math.round(100 * s.done / s.total) : (s.finished ? 100 : 0));
  $('#dupScan').disabled = s.running; $('#dupCancel').hidden = !s.running;
  $('#dupStat').textContent = s.running ? `Compar ${s.done.toLocaleString(LOCALE)}/${s.total.toLocaleString(LOCALE)} poze (prag ${s.threshold})…`
    : s.error ? s.error : s.finished ? `${s.n_groups} grupuri la prag ${s.threshold} · ${s.seconds}s (rezultatele rămân până la o nouă căutare)` : 'Apasă „Caută”.';
  if (DUP.wasRunning && !s.running) { DUP.wasRunning = false; if (s.finished) dupLoad(true); }
  if (s.running) DUP.wasRunning = true;
  return s;
}
async function dupLoad(reset) {
  if (reset) { DUP.offset = 0; $('#dupList').replaceChildren(); }
  try {
    const r = await api(`/api/duplicates/groups?kind=${DUP.tab}&offset=${DUP.offset}&limit=10`);
    DUP.total = r.total; DUP.offset += 10; r.groups.forEach(g => $('#dupList').appendChild(dupGroup(g)));
    $('#dupMore').hidden = DUP.offset >= r.total;
    if (!$('#dupList').children.length) $('#dupList').appendChild(el('div', 'sub', DUP.tab === 'exact' ? 'Nu există fișiere identice.' : (DUP.total ? 'Nimic de arătat.' : 'Niciun grup la acest prag.')));
  } catch (e) { toast(e.message, 5000); }
}
function dupGroup(g) {
  const box = el('div', 'dgrp'), head = el('div', 'row'), mem = el('div', 'dmembers'); let keep = g.keep;
  head.append(el('b', '', `${g.kind === 'exact' ? 'Identice' : 'Asemănătoare'} · ${poze(g.members.length)}`), el('span', 'sub', g.kind === 'near' ? `similaritate minimă ${(g.score * 100).toFixed(1)}%` : 'același conținut'));
  const paint = () => mem.querySelectorAll('.dmem').forEach(m => { m.classList.toggle('keep', +m.dataset.id === keep); m.querySelector('.rk span').textContent = +m.dataset.id === keep ? 'Se păstrează' : 'Se exclude'; });
  g.members.forEach(m => {
    const c = el('div', 'dmem'); c.dataset.id = m.id; const img = el('img'); img.loading = 'lazy'; img.src = '/api/thumb/' + m.id; img.title = 'Deschide imaginea întreagă'; img.onclick = e => { e.stopPropagation(); window.open('/api/image/' + m.id, '_blank', 'noopener'); };
    const di = el('div', 'di'); di.append(el('b', '', (m.fav ? '♥ ' : '') + m.name), el('span', '', m.rel), el('span', '', `${m.w}×${m.h} · ${fmtSize(m.size)} · ${m.date}`));
    const rk = el('label', 'rk'), r = el('input'); r.type = 'radio'; r.name = 'keep-' + g.key; r.checked = m.id === keep; r.onchange = () => { keep = m.id; paint(); }; rk.append(r, el('span', ''));
    c.append(img, di, rk); c.onclick = () => { r.checked = true; keep = m.id; paint(); }; mem.appendChild(c);
  });
  const act = el('div', 'row'), ok = el('button', 'btn pri sm', 'Păstrează selecția, exclude restul'), ign = el('button', 'btn sm', 'Ignoră grupul');
  ok.onclick = async () => { try { const r = await impPost('/api/duplicates/resolve', { keep, others: g.members.map(m => m.id).filter(i => i !== keep) });
      box.remove(); DUP.changed = true; if (DUP.tab === 'exact') DUP.offset = Math.max(0, DUP.offset - 1); delResultToast(r); } catch (e) { toast(e.message, 5000); } };
  ign.onclick = async () => { await impPost('/api/duplicates/ignore', { ids: g.members.map(m => m.id) }); box.remove(); if (DUP.tab === 'exact') DUP.offset = Math.max(0, DUP.offset - 1); };
  const cmp = el('button', 'btn sm', 'Compară');
  cmp.onclick = () => { if (g.members.length >= 2) cmpOpen(g.members[0], g.members[1], g.members); };
  cmp.disabled = g.members.length < 2;
  act.append(ok, cmp, ign); box.append(head, mem, act); paint(); return box;
}

// ---------- evenimente ----------
const EV = { offset: 0, total: 0, hidden: 0, loading: false };
function fmtRange(e) {
  const a = new Date(e.t0 * 1000), b = new Date(e.t1 * 1000), D = d => d.toLocaleDateString(LOCALE, { day: 'numeric', month: 'short', year: 'numeric' }),
    T = d => d.toLocaleTimeString(LOCALE, { hour: '2-digit', minute: '2-digit' });
  return D(a) === D(b) ? `${D(a)}, ${T(a)}–${T(b)}` : `${D(a)} – ${D(b)}`;
}
function enterEvents() {
  if (S.view === 'events') return;
  layoutOff(); // Curăță virtualizarea la schimbarea vizualizării
  clearSel(); closeLb(); hidePill(); showEmpty(''); setView('events');
  try { $('#evGap').value = localStorage.getItem('pfh_evgap') || '12'; $('#evMin').value = localStorage.getItem('pfh_evmin') || '5'; $('#evVid').checked = localStorage.getItem('pfh_evvid') !== '0'; $('#evKm').value = localStorage.getItem('pfh_evkm') || '50'; $('#evTrip').value = localStorage.getItem('pfh_evtrip') || '3'; } catch (e) {}
  S.items = []; grid.replaceChildren(); window.scrollTo({ top: 0 }); updateTrashLabels(); eventsLoad(true);
}
async function eventsLoad(reset) {
  if (S.view !== 'events' || EV.loading) return;
  if (reset) { EV.offset = 0; grid.replaceChildren(); } else if (EV.offset >= EV.total) return;
  EV.loading = true;
  try {
    const r = await api(`/api/events?gap=${$('#evGap').value}&min=${$('#evMin').value}&km=${$('#evKm').value}&trip=${$('#evTrip').value}&video=${$('#evVid').checked ? 1 : 0}&offset=${EV.offset}&limit=40`); if (S.view !== 'events') return;
    EV.total = r.total; EV.offset += 40; const frag = document.createDocumentFragment(); r.items.forEach(e => frag.appendChild(makeEventCard(e))); grid.appendChild(frag);
    $('#evGeoNote').textContent = r.gps_pending ? `Se citește locația pentru ${poze(r.gps_pending)}; reîncarcă în câteva secunde.`
      : (!r.geo ? 'Numele orașelor lipsesc: rulează „python download_geonames.py” o dată (cu internet).' : '');
    EV.hidden = r.hidden; evInfo();
    showEmpty(r.total ? '' : 'Niciun eveniment', 'Încearcă o pauză mai lungă sau un minim mai mic de poze.');
  } catch (e) { toast(e.message, 5000); } finally { EV.loading = false; }
}
function evInfo() {
  $('#evInfo').textContent = EV.total ? tr(nr(EV.total, 'eveniment', 'evenimente')) + (EV.hidden ? ' · ' + tr(`${EV.hidden.toLocaleString(LOCALE)} ascunse: au deja album`) : '') : tr('niciun eveniment la aceste setări');
}
function makeEventCard(e) {
  const c = el('div', 'card ev'), th = el('div', 'thumb'), img = el('img'), title = fmtRange(e);
  img.loading = 'lazy'; img.alt = title; img.src = '/api/thumb/' + e.cover; fadeIn(img); th.appendChild(img); th.appendChild(el('div', 'score', poze(e.n)));
  const m = el('div', 'meta'), act = el('div', 'row'), mk = el('button', 'btn sm', 'Creează album');
  const where = e.place ? (e.place.name || `${e.place.lat.toFixed(3)}, ${e.place.lon.toFixed(3)}`) : '';
  mk.onclick = async ev => { ev.stopPropagation(); const n = await askText('Numele albumului:', { value: [where, title, e.hint].filter(Boolean).join(' · '), ok: 'Creează' }); if (!n) return;
    try { const r = await impPost('/api/events/album', { name: n.trim(), t0: e.t0, t1: e.t1, video: $('#evVid').checked }); toast(`Album creat cu ${poze(r.added)}.`); loadColl();
      c.remove(); EV.total--; EV.offset--; EV.hidden++; evInfo(); if (!grid.children.length) eventsLoad(true);   // sugestia cu album iese din listă (offset-ul scade ca pagina următoare să nu sară un eveniment)
    } catch (err) { toast(err.message, 5000); } };
  act.appendChild(mk); m.append(el('h4', '', title), el('div', 'date', [e.place ? '📍 ' + where : '', e.hint ? '#' + e.hint : ''].filter(Boolean).join('  ') || ' '), act); c.append(th, m);
  kbCard(c, title); c.onclick = () => { S.t0 = e.t0; S.t1 = e.t1; S.tlabel = title; S.coll = null; S.tag = null; S.kind = $('#evVid').checked ? null : 'image'; S.folder = null; S.df = S.dt = S.dlabel = ''; S.q = ''; S.sim = null; $('#q').value = ''; $('#btnClr').hidden = true;
    markTree(); loadColl(); leaveView(); };
  return c;
}
$('#evBack').onclick = () => leaveView(); // leaveView vine din admin.js (încărcat mai târziu)
$('#evGap').onchange = () => { try { localStorage.setItem('pfh_evgap', $('#evGap').value); } catch (e) {} eventsLoad(true); };
$('#evMin').onchange = () => { try { localStorage.setItem('pfh_evmin', $('#evMin').value); } catch (e) {} eventsLoad(true); };
$('#evKm').onchange = () => { try { localStorage.setItem('pfh_evkm', $('#evKm').value); } catch (e) {} eventsLoad(true); };
$('#evVid').onchange = () => { try { localStorage.setItem('pfh_evvid', $('#evVid').checked ? '1' : '0'); } catch (e) {} eventsLoad(true); };
$('#evTrip').onchange = () => { try { localStorage.setItem('pfh_evtrip', $('#evTrip').value); } catch (e) {} eventsLoad(true); };

// ---------- raport de spațiu ----------
async function enterSpace() {
  if (S.view === 'space') return; clearSel(); closeLb(); hidePill(); showEmpty(''); setView('space'); S.items = []; grid.replaceChildren(); window.scrollTo({ top: 0 }); updateTrashLabels();
  const box = $('#spaceView'); box.replaceChildren(el('div', 'sub', 'Se calculează…'));
  try { renderSpace(await api('/api/reports/space')); } catch (e) { box.replaceChildren(el('div', 'sub', e.message)); }
}
function barList(rows, nameKey, max) {
  const box = el('div'); rows.forEach(r => { const row = el('div', 'rb'), bar = el('div', 'bar'), i = el('i'); i.style.width = Math.max(2, Math.round(100 * r.bytes / (max || 1))) + '%'; bar.appendChild(i);
    row.append(el('span', 'nm', String(r[nameKey])), bar, el('span', 'vl', `${fmtSize(r.bytes)} · ${r.count.toLocaleString(LOCALE)}`)); row.querySelector('.nm').title = String(r[nameKey]); box.appendChild(row); }); return box;
}
function renderSpace(rep) {
  const box = $('#spaceView'); box.replaceChildren(); const sec = (title, ...kids) => { const s = el('div', 'repbox'); s.appendChild(el('h3', '', title)); kids.forEach(k => s.appendChild(k)); return s; };
  const head = el('div', 'row'); head.append(el('h2', '', 'Raport de spațiu'), el('span', 'grow'), (() => { const b = el('button', 'btn sm', 'Reîmprospătează'); b.onclick = () => { S.view = 'library'; enterSpace(); }; return b; })());
  const stat = (l, v, s) => { const d = el('div', 'stat'); d.append(el('small', '', l), el('b', '', v)); if (s) d.appendChild(el('em', '', s)); return d; };
  const cards = el('div', 'cards4'); cards.append(stat('Poze în bibliotecă', rep.photos.toLocaleString(LOCALE)), stat('Spațiu ocupat', fmtSize(rep.bytes), `medie ${fmtSize(rep.avg)} / poză`),
    stat('Recuperabil', fmtSize(rep.reclaimable), 'duplicate identice + coș'), stat('Index + miniaturi', fmtSize(rep.data.index_db + rep.data.library_db + rep.data.thumbs), `index ${fmtSize(rep.data.index_db)} · date tale ${fmtSize(rep.data.library_db)}`));
  const dup = rep.duplicates, rrow = (txt, label, fn) => { const r = el('div', 'rrow'), b = el('button', 'btn sm', label); b.onclick = fn; r.append(el('span', '', txt), b); return r; };
  const rec = sec('Spațiu recuperabil',
    rrow(dup.groups ? `${dup.extra_files.toLocaleString(LOCALE)} copii identice în ${dup.groups.toLocaleString(LOCALE)} grupuri: ${fmtSize(dup.extra_bytes)}` : 'Nu există duplicate identice.', 'Revizuiește duplicatele', dupOpen),
    rrow(rep.trash.count ? `Coș: ${fisiere(rep.trash.count)}, ${fmtSize(rep.trash.bytes)}` : 'Coșul e gol.', 'Deschide coșul', enterTrash));
  const maxOf = rows => Math.max(...rows.map(r => r.bytes), 1), grid2 = el('div', 'cards4'); grid2.style.gridTemplateColumns = 'repeat(auto-fit,minmax(320px,1fr))';
  grid2.append(sec('Pe ani', barList(rep.years, 'year', maxOf(rep.years))), sec('Pe formate', barList(rep.formats, 'format', maxOf(rep.formats))),
    sec('Pe foldere (primul nivel)', barList(rep.folders, 'folder', maxOf(rep.folders))), sec('Subfoldere cele mai mari', barList(rep.subfolders, 'folder', maxOf(rep.subfolders))));
  const big = el('div', 'tgrid'); S.items = rep.largest.map(x => Object.assign({}, x));
  S.items.forEach((it, i) => { const c = el('div', 'titem'), img = el('img'), ti = el('div', 'ti'); img.loading = 'lazy'; img.src = '/api/thumb/' + it.id; img.alt = it.name;
    ti.append(el('b', '', it.name), el('span', '', it.rel), el('span', '', `${fmtSize(it.size)} · ${it.w}×${it.h}`)); c.append(img, ti); c.onclick = () => openLb(i); it._el = c; big.appendChild(c); });
  box.append(head, cards, rec, grid2, sec('Cele mai mari fișiere (click = deschide; poți muta în coș din vizualizare)', big));
}

// ---------- căutări salvate ----------
const SAVED = { items: [] };
const hasSpec = () => !!(S.q || S.tag || S.coll || S.folder || S.df || S.dt);
const currentSpec = () => ({ q: S.sim ? '' : S.q, tag: S.tag, album_id: S.coll && S.coll.type === 'album' ? S.coll.id : null, fav: !!(S.coll && S.coll.type === 'fav'),
  folder_key: S.folder ? S.folder.key : null, folder_label: S.folder ? S.folder.label : '', df: S.df || null, dt: S.dt || null, sort: $('#sort').value, k: +$('#k').value, nl: S.noNl ? 0 : 1, video: !!S.video });
function sameSpec(it) {
  if (S.sim || S.t0 !== null || S.view !== 'library') return false; const sp = it.spec, rs = it.resolved, cur = currentSpec();
  return (sp.q || '') === (cur.q || '') && (sp.tag || null) === (cur.tag || null) && !!sp.fav === cur.fav && (rs.album_id || null) === (cur.album_id || null)
    && (rs.folder_key || null) === (cur.folder_key || null) && (sp.df || null) === (cur.df || null) && (sp.dt || null) === (cur.dt || null);
}
const matchSaved = () => SAVED.items.find(sameSpec) || null;
async function loadSaved() { try { SAVED.items = (await api('/api/saved')).items; renderSaved(); renderViewTitle(); } catch (e) {} }
function renderSaved() {
  const box = $('#navSaved'); if (!box) return; const cur = matchSaved();
  box.replaceChildren(...SAVED.items.map(it => {
    const row = el('div', 'ni nirow' + (cur && cur.id === it.id ? ' on' : '') + (it.broken ? ' broken' : '')), main = el('button', 'nimain'), ic0 = el('span', 'nic');
    main.type = 'button'; row.setAttribute('role', 'group'); row.setAttribute('aria-label', it.name); if (cur && cur.id === it.id) main.setAttribute('aria-current', 'true');
    ic0.innerHTML = ic('star'); main.append(ic0, el('span', 'nt', it.name)); if (it.count !== null) main.append(el('span', 'nc', it.count.toLocaleString(LOCALE)));
    const ren = el('button', 'mini', '✎'), del = el('button', 'mini del', '✕'); ren.title = 'Redenumește'; del.title = 'Șterge căutarea salvată'; ren.type = del.type = 'button'; ren.setAttribute('aria-label', 'Redenumește'); del.setAttribute('aria-label', 'Șterge căutarea salvată');
    ren.onclick = async e => { e.stopPropagation(); const n = await askText('Nume nou:', { value: it.name, ok: 'Redenumește' }); if (!n) return;
      try { await api(`/api/saved/${it.id}`, { method: 'PATCH', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name: n.trim() }) }); loadSaved(); } catch (err) { toast(err.message, 5000); } };
    del.onclick = async e => { e.stopPropagation(); if (!await ask({ body: `Ștergi căutarea salvată „${it.name}”? Pozele nu sunt afectate.`, ok: 'Șterge', danger: true })) return; await api(`/api/saved/${it.id}`, { method: 'DELETE' }); loadSaved(); };
    row.append(main, ren, del); main.title = it.broken ? 'Albumul sau folderul din această căutare nu mai există' : (it.spec.q ? `Căutare: ${it.spec.q}` : 'Căutare salvată'); main.onclick = () => { applySaved(it); navAfterPick(); }; return row; }));
  if (!SAVED.items.length) box.appendChild(el('div', 'sub', 'Folosește ★ Salvează din bara de unelte.'));
}
function applySaved(it) {
  const sp = it.spec, rs = it.resolved; if (it.broken) toast('Albumul sau folderul acestei căutări nu mai există; se aplică restul filtrelor.', 5000);
  S.t0 = S.t1 = null; S.tlabel = ''; S.sim = null; S.kind = null; S.noNl = sp.nl === 0; S.video = !!sp.video; $('#vidInc').checked = S.video; S.tag = sp.tag || null;
  S.coll = sp.fav ? { type: 'fav' } : rs.album_id ? { type: 'album', id: rs.album_id, name: sp.album } : null;
  S.folder = rs.folder_key ? { key: rs.folder_key, label: sp.folder_label || sp.folder } : null;
  S.df = sp.df || ''; S.dt = sp.dt || ''; S.dlabel = S.df || S.dt ? `${S.df || '…'} → ${S.dt || '…'}` : '';
  S.q = sp.q || ''; $('#q').value = S.q; $('#btnClr').hidden = !S.q; $('#sort').value = sp.sort;
  const opts = [...$('#k').options].map(o => +o.value); $('#k').value = String(opts.reduce((a, b) => Math.abs(b - sp.k) < Math.abs(a - sp.k) ? b : a));
  markTree(); loadColl(); refilter();
}
function suggestName(sp) {
  const parts = []; if (sp.q) parts.push(sp.q); if (sp.tag) parts.push('#' + sp.tag); if (S.coll && S.coll.type === 'album') parts.push(S.coll.name); if (sp.fav) parts.push('Favorite');
  if (S.folder) parts.push(S.folder.label); if (S.df || S.dt) parts.push(S.dlabel); return parts.join(' · ').slice(0, 60);
}
$('#btnSave').onclick = async () => {
  const sp = currentSpec(), n = await askText('Nume pentru căutarea salvată:', { value: suggestName(sp), ok: 'Salvează' }); if (!n) return;
  try { await impPost('/api/saved', { name: n.trim(), ...sp }); toast('Căutare salvată: apare în bara laterală și se actualizează singură.', 5000); loadSaved(); } catch (e) { toast(e.message, 6000); }
};

// ---------- navigare: foldere ----------
const NAV = { loaded: false };
function markTree() {
  document.querySelectorAll('#navFolders .tn').forEach(r => { const on = !!S.folder && r.dataset.key === S.folder.key, nm = r.querySelector('.nm'); r.classList.toggle('on', on); if (on) nm.setAttribute('aria-current', 'true'); else nm.removeAttribute('aria-current'); });
}
function setFolder(key, label) { S.folder = { key, label }; markTree(); loadColl(); refilter(); navAfterPick(); }
async function loadNodes(key, box, depth) {
  const r = await api('/api/tree?key=' + encodeURIComponent(key));
  box.replaceChildren(...r.children.map(n => {
    const wrap = el('div'), row = el('div', 'tn'), caret = n.has_children ? el('button', 'caret', '▸') : el('span', 'caret'), nm = el('button', 'nm', depth === 0 ? n.name.split(/[\\/]/).filter(Boolean).pop() || n.name : n.name), ct = el('span', 'ct', n.count.toLocaleString(LOCALE));
    row.dataset.key = n.key; nm.title = n.name; nm.type = 'button';
    if (n.has_children) { caret.type = 'button'; caret.setAttribute('aria-expanded', 'false'); caret.setAttribute('aria-label', 'Extinde folderul'); } row.append(caret, nm, ct); wrap.appendChild(row);
    nm.onclick = () => setFolder(n.key, nm.textContent);
    if (n.has_children) { let kids = null; caret.onclick = async () => {
      if (kids) { kids.hidden = !kids.hidden; caret.textContent = kids.hidden ? '▸' : '▾'; caret.setAttribute('aria-expanded', String(!kids.hidden)); caret.setAttribute('aria-label', kids.hidden ? 'Extinde folderul' : 'Restrânge folderul'); return; }
      kids = el('div', 'tc'); wrap.appendChild(kids); caret.textContent = '▾'; caret.setAttribute('aria-expanded', 'true'); caret.setAttribute('aria-label', 'Restrânge folderul'); await loadNodes(n.key, kids, depth + 1); markTree(); }; }
    return wrap; }));
  markTree();
}
const wideNav = () => window.innerWidth >= 1100;
function navAfterPick() { if (!wideNav()) navToggle(false); }
function navToggle(open) {
  if (wideNav()) { const hide = open === undefined ? !document.body.classList.contains('navhidden') : !open; document.body.classList.toggle('navhidden', hide); try { localStorage.setItem('pfh_nav', hide ? 'hidden' : 'open'); } catch (e) {} }
  else { const o = open !== undefined ? open : !$('#nav').classList.contains('open'); $('#nav').classList.toggle('open', o); $('#navScrim').classList.toggle('show', o); navInert();
    if (o) { const f = $('#nav').querySelector('button, a[href], [tabindex="0"]'); if (f) f.focus(); } else if ($('#nav').contains(document.activeElement)) $('#btnNav').focus(); }
  navInert();
}
// sub 1100 px navigarea închisă iese din ordinea de tab (inert); butonul spune dacă e deschisă
function navInert() { const n = $('#nav'), open = wideNav() ? !document.body.classList.contains('navhidden') : n.classList.contains('open'); n.inert = !wideNav() && !open; $('#btnNav').setAttribute('aria-expanded', String(open)); }
document.addEventListener('keydown', e => { if (e.key === 'Escape' && !wideNav() && $('#nav').classList.contains('open')) navToggle(false); });
function loadSection(k) { if (k === 'fold') loadNodes('', $('#navFolders'), 0).catch(() => {}); }
function navReload() { ['fold'].forEach(k => { const s = document.querySelector(`.ns[data-k=${k}]`); if (s && !s.classList.contains('collapsed')) loadSection(k); }); }
$('#btnNav').onclick = () => navToggle(); $('#navScrim').onclick = () => navToggle(false);
window.addEventListener('resize', () => { if (wideNav()) { $('#nav').classList.remove('open'); $('#navScrim').classList.remove('show'); } navInert(); });
function setDens(v) { document.documentElement.style.setProperty('--cw', v + 'px'); L.target = +v || 230; try { localStorage.setItem('pfh_dens', v); } catch (e) {} layoutRelayout(); }
$('#dens').oninput = () => setDens($('#dens').value);
function initShell() {
  try { if (wideNav() && localStorage.getItem('pfh_nav') === 'hidden') document.body.classList.add('navhidden'); } catch (e) {}
  navInert();
  document.querySelectorAll('.ns').forEach(s => { const k = s.dataset.k; let c = !!({ fold: 1 })[k];
    try { const v = localStorage.getItem('pfh_ns_' + k); if (v !== null) c = v === '1'; } catch (e) {}
    s.classList.toggle('collapsed', c);
    const hd = s.querySelector('.nsh'); hd.setAttribute('aria-expanded', String(!c));   // starea secțiunii pliabile pentru cititoarele de ecran
    hd.onclick = () => { s.classList.toggle('collapsed'); const nc = s.classList.contains('collapsed'); hd.setAttribute('aria-expanded', String(!nc)); try { localStorage.setItem('pfh_ns_' + k, nc ? '1' : '0'); } catch (e) {} if (!nc) loadSection(k); }; });
  let d = 230; try { d = +localStorage.getItem('pfh_dens') || 230; } catch (e) {}
  $('#dens').value = d; document.documentElement.style.setProperty('--cw', d + 'px'); L.target = d; navReload();
}
// ajutor + scurtături globale
const helpToggle = v => $('#help').classList.toggle('open', v);
$('#btnHelp').onclick = () => helpToggle(true); $('#helpClose').onclick = () => helpToggle(false); $('#help').addEventListener('click', e => { if (e.target.id === 'help') helpToggle(false); });
{ const k = $('#keysOn'); k.checked = keysOn(); k.onchange = () => { try { localStorage.setItem('pfh_keys', k.checked ? 'on' : 'off'); } catch (e) {} }; }
document.addEventListener('keydown', e => {
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  if (/INPUT|SELECT|TEXTAREA/.test(document.activeElement.tagName)) { if (e.key === 'Escape') { hideSugg(); document.activeElement.blur(); } return; }
  if (document.querySelector('.overlay.open') || !keysOn()) return;
  if (e.key === '/') { e.preventDefault(); $('#q').focus(); } else if (e.key === 'b' || e.key === 'B') navToggle(); else if (e.key === '?') helpToggle(true);
});

