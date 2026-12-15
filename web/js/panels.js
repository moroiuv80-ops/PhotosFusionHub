// ---------- panou Local AI ----------
let logSeq = 0;
// Panou în taburi (WAI-ARIA tabs: săgeți/Home/End mută focusul și selecția); ultimul tab ales se păstrează între deschideri
function dashTab(k, focus) { tabMark($('#dashTabs'), k, focus); document.querySelectorAll('#dash .dp').forEach(p => { p.hidden = p.dataset.k !== k; }); }
tabKeys($('#dashTabs'), dashTab);
function openDash() { $('#dash').classList.add('open'); watchBench(); refreshStatus(); refreshLogs(); loadFolders(); loadUsers(); loadSkipped(); }
function closeDash() { $('#dash').classList.remove('open'); }
$('#btnDash').onclick = openDash; $('#dashClose').onclick = closeDash; $('#dash').addEventListener('click', e => { if (e.target.id === 'dash') closeDash(); });
$('#btnClrLogs').onclick = () => { $('#logs').replaceChildren(); };
async function refreshLogs() {
  try { const r = await api('/api/logs?after=' + logSeq); const box = $('#logs');
    r.items.forEach(l => { logSeq = l.seq; const d = el('div'); d.textContent = `[${l.t}] ${l.msg}`; box.appendChild(d); });
    if (r.items.length) box.scrollTop = box.scrollHeight; } catch (e) {}
}
async function loadFolders() {
  try { const r = await api('/api/folders'); $('#folders').replaceChildren(...r.folders.map(f => {
    const row = el('div', 'frow' + (f.exists ? '' : ' miss')), s = el('span', 'mono', f.path + (f.exists ? '' : '  (nu există)')), b = el('button', 'btn sm bad', 'Elimină');
    b.onclick = async () => { if (!await ask({ body: `Elimin folderul din listă?\n${f.path}\nPozele lui vor ieși din index la următoarea scanare (fișierele rămân pe disc).`, ok: 'Elimină', danger: true })) return;
      try { await api('/api/folders?path=' + encodeURIComponent(f.path), { method: 'DELETE' }); loadFolders(); } catch (e) { toast(e.message); } };
    row.append(s, b); return row; })); } catch (e) {}
}
const addFolder = async inp => {
  const v = inp.value.trim(); fieldError(inp); if (!v) return false;
  try { await api('/api/folders', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ path: v }) }); inp.value = ''; loadFolders(); return true; }
  catch (e) { fieldError(inp, e.message); return false; }
};
$('#btnAddFolder').onclick = () => addFolder($('#newFolder'));
// C6: ghid de prima rulare (folder → scanare → gata), în starea goală a bibliotecii nefiltrate; se reîmprospătează din refreshStatus
async function frRender() {
  if ($('#firstRun').hidden) return;
  let fs = []; try { fs = (await api('/api/folders')).folders; } catch (e) { return; }
  const sc = (S.st && S.st.scan) || {}, run = !!sc.running, admin = !!(ME && ME.role === 'admin'), ok = fs.length > 0;
  $('#frFolders').replaceChildren(...fs.map(f => el('div', '', (f.exists ? '✓ ' : '⚠ ') + f.path + (f.exists ? '' : tr('  (nu există)')))));
  $('#frForm').hidden = !admin; $('#frNoAdmin').hidden = admin;
  $('#frScan').hidden = !admin || !ok; $('#frScan').disabled = run;
  $('#frScanTxt').textContent = !ok ? tr('Mai întâi alege folderul.') : run ? tr('Se scanează…') + (sc.total ? ' ' + (sc.done || 0).toLocaleString(LOCALE) + '/' + sc.total.toLocaleString(LOCALE) : '')
    : sc.phase === 'done' ? tr('Scanarea s-a terminat, dar nu am găsit poze în folder. Verifică folderul ales.') : tr('Pornește scanarea: pozele din folder intră în bibliotecă.');
  $('#frS1').classList.toggle('done', ok); $('#frS2').classList.toggle('done', run || sc.phase === 'done');
}
$('#frForm').onsubmit = async e => { e.preventDefault(); if (await addFolder($('#frPath'))) { await frRender(); $('#frScan').focus(); } };
$('#frScan').onclick = async () => { try { await api('/api/scan', { method: 'POST' }); } catch (e) { toast(e.message, 5000); } await refreshStatus(); };
$('#libImportBtn').onclick = () => $('#libFile').click();
$('#libFile').onchange = async e => {
  const f = e.target.files[0]; e.target.value = ''; if (!f) return;
  const fd = new FormData(); fd.append('file', f);
  try { const r = await api('/api/library/import', { method: 'POST', body: fd }); const n = r.imported;
    toast(`Importat: ${n.user_tags} etichete, ${n.suppressed_tags} șterse, ${n.excluded} excluderi.`, 5000); refreshStatus(); }
  catch (err) { toast(err.message, 6000); }
};
$('#btnScan').onclick = async () => { await api('/api/scan', { method: 'POST' }); refreshStatus(); };   // același POST ca butonul „Scanează” din ghidul de prima rulare (#frScan)
const startJob = async job => { try { const r = await impPost('/api/scan', { job }); if (!r.started) toast('O scanare rulează deja.'); } catch (e) { toast(e.message, 6000); } refreshStatus(); };
$('#btnFaces').onclick = () => startJob('faces'); $('#btnEmbed').onclick = () => startJob('embed');
$('#btnStop').onclick = async () => { await api('/api/scan/stop', { method: 'POST' }); refreshStatus(); };
// fișierele pe care indexarea nu le-a putut citi (doar administratorul): lista se reîncarcă la deschiderea Panoului și după fiecare scanare
async function loadSkipped() {
  if (!(ME && ME.role === 'admin')) return;
  try {
    const r = await api('/api/skipped');
    $('#scanSkipped').hidden = $('#skippedList').hidden = !r.total;
    $('#scanSkippedTxt').textContent = `${fisiere(r.total)} nu s-au putut indexa.`;
    $('#skippedList').replaceChildren(...r.items.map(i => { const d = el('div'); d.append(el('span', '', i.path), el('span', '', i.reason)); return d; }));
  } catch (e) {}
}
$('#btnSkipRetry').onclick = async () => {
  try { await api('/api/skipped/retry', { method: 'POST' }); toast('Reîncerc fișierele…'); }
  catch (e) { toast(e.message, 5000); }
  loadSkipped(); refreshStatus();
};
$('#btnReset').onclick = async () => {
  if (!await ask({ body: 'Ștergi indexul (vectori și miniaturi)?\nEtichetele tale manuale și excluderile se păstrează. Pozele de pe disc nu se ating, dar re-indexarea poate dura ore. O copie a indexului rămâne în data/backups.', ok: 'Șterge', danger: true })) return;
  try { await api('/api/reset', { method: 'POST' }); toast('Index resetat.'); refreshStatus(); loadGallery(true); } catch (e) { toast(e.message, 5000); }
};

// ---------- galerie live (în timpul indexării) ----------
const pill = $('#newPill');
function hidePill() { pill.classList.remove('show'); }
pill.onclick = () => { hidePill(); window.scrollTo({ top: 0 }); loadGallery(true); };
function liveGallery(s) {
  if (S.mode !== 'gallery' || S.view !== 'library') { hidePill(); return; }
  if (S.seen === null) { S.seen = s.indexed; return; }
  const diff = s.indexed - S.seen; if (!diff || S.loading) return;
  const free = window.scrollY < 150 && !S.sel.size && !$('#lb').classList.contains('open') && !$('#dash').classList.contains('open');
  if (free && (Math.abs(diff) >= 24 || Date.now() - S.lastAuto > 3000)) { S.lastAuto = Date.now(); hidePill(); loadGallery(true); }
  else { pill.textContent = diff > 0 ? (diff === 1 ? '↑ o poză nouă — arată' : `↑ ${poze(diff)} noi — arată`) : 'Biblioteca s-a modificat — reîncarcă'; pill.classList.add('show'); }
}

// ---------- favorite ----------
async function setFav(items, value) {
  try {
    await impPost('/api/bulk/favorite', { ids: items.map(i => i.id), value });
    items.forEach(it => { it.fav = value; if (it._heart) { it._heart.classList.toggle('on', value); if (value) { it._heart.classList.add('pop'); setTimeout(() => it._heart && it._heart.classList.remove('pop'), 400); } } });
    if (S.items[S.cur] && items.includes(S.items[S.cur])) lbHeart(S.items[S.cur]);
    if (S.coll && S.coll.type === 'fav' && !value) items.forEach(it => { if (it._el && S.mode === 'gallery') it._el.style.opacity = '.35'; });
  } catch (e) { toast(e.message, 5000); }
}
// arhivă: ascunde pozele din galeria principală (rămân în album și în „Arhivă”); în vizualizarea Arhivă același buton le scoate
async function setArchive(items, value) {
  try { await impPost('/api/bulk/archive', { ids: items.map(i => i.id), value }); clearSel(); toast(tr((value ? 'Mutate în arhivă: ' : 'Scoase din arhivă: ') + items.length)); refilter(); }
  catch (e) { toast(e.message, 5000); }
}
$('#lbArchive').onclick = () => { const it = S.items[S.cur]; if (it) { closeLb(); setArchive([it], !(S.coll && S.coll.type === 'archive')); } };
$('#lbFav').onclick = () => { const it = S.items[S.cur]; if (it) setFav([it], !it.fav); };
$('#btnSim').onclick = () => { const it = S.items[S.cur]; if (it) startSimilar(it); };

// ---------- colecții: favorite + albume ----------
function navItem(icon, label, count, on, fn, title) {
  const b = el('button', 'ni' + (on ? ' on' : '')), ic0 = el('span', 'nic'); if (on) b.setAttribute('aria-current', 'true'); ic0.innerHTML = ic(icon); b.append(ic0, el('span', 'nt', label));
  if (count !== null && count !== undefined) b.append(el('span', 'nc', Number(count).toLocaleString(LOCALE))); if (title) b.title = title;
  b.onclick = () => { fn(); navAfterPick(); }; return b;
}
let LIBSIG = '';
function resetAll() { S.t0 = S.t1 = null; S.tlabel = ''; S.coll = null; S.tag = null; S.kind = null; S.folder = null; S.df = S.dt = S.dlabel = ''; S.sim = null; S.geo = null; S.place = null; S.person = null; S.stack = null; S.q = ''; $('#q').value = ''; $('#btnClr').hidden = true; markTree(); loadColl(); refilter(); }
function renderLib(force) {
  const st = S.st; if (!st) return; const tr = st.trash ? st.trash.count : 0, fav = st.library ? st.library.favorites : 0, v = S.view;
  const kinds = st.kinds || { image: st.indexed, video: 0 };
  const sig = [st.indexed, fav, tr, v, S.coll ? S.coll.type + (S.coll.id || '') : '', S.tag, S.person && S.person.id, S.kind, kinds.video, S.folder && S.folder.key, S.df, S.dt, S.t0, S.sim && S.sim.id, PPL.list.length, PPL.allowed].join('|');
  if (!force && sig === LIBSIG) return; LIBSIG = sig;
  const isFav = !!S.coll && S.coll.type === 'fav', filtered = S.coll || S.tag || S.person || S.kind || S.folder || S.df || S.dt || S.t0 !== null || S.sim, lib = v === 'library';
  $('#navLib').replaceChildren(
    navItem('image', 'Toată biblioteca', st.indexed, !filtered && lib, resetAll),
    ...(kinds.video ? [navItem('image', 'Poze', kinds.image, S.kind === 'image' && lib, () => setKind('image')),
                       navItem('video', 'Videoclipuri', kinds.video, S.kind === 'video' && lib, () => setKind('video'))] : []),
    navItem('archive', 'Arhivă', null, S.coll && S.coll.type === 'archive' && lib, () => { S.coll = S.coll && S.coll.type === 'archive' ? null : { type: 'archive' }; if (S.coll) { S.kind = null; clearLoc(); clearEvent(); } loadColl(); refilter(); }),
    navItem('heart', 'Favorite', fav, isFav && lib, () => { S.coll = isFav ? null : { type: 'fav' }; if (S.coll) { S.kind = null; clearLoc(); clearEvent(); } loadColl(); refilter(); }),
    ...(PPL.allowed ? [navItem('users', 'Persoane', PPL.list.length, v === 'people', enterPeople, 'Persoane, fișe, locații și arbore genealogic')] : []),
    navItem('pin', 'Hartă', null, v === 'map', enterMap, 'Pozele cu locație, pe o hartă offline'),
    navItem('calendar', 'Evenimente', null, v === 'events', enterEvents, 'Poze grupate automat după momentul în care au fost făcute'),
    navItem('trash', 'Coș', tr, v === 'trash', enterTrash, 'Fișiere șterse, păstrate temporar'));
  $('#navTools').replaceChildren(
    navItem('copy', 'Duplicate', null, false, dupOpen, 'Duplicate identice și poze asemănătoare'),
    navItem('layers', 'Stive', null, false, stkOpen, 'Propuneri de stive: perechi (RAW+JPEG, HEIC+JPG) și rafale'),
    navItem('chart', 'Spațiu', null, v === 'space', enterSpace, 'Raport: cât ocupă biblioteca și ce se poate recupera'));
}
function setKind(k) { S.kind = S.kind === k ? null : k; if (S.kind) S.coll = null; if (S.view !== 'library') { leaveView(); return; } loadColl(); refilter(); }   // Poze / Videoclipuri înlocuiesc Favorite / albumul
function renderViewTitle() {
  const sv = matchSaved();
  $('#viewTitle').textContent = sv ? '★ ' + sv.name : S.coll && S.coll.type === 'fav' ? 'Favorite' : S.coll && S.coll.type === 'archive' ? 'Arhivă' : S.coll && S.coll.type === 'album' ? 'Album: ' + S.coll.name : 'Toată biblioteca';
  if (S.view === 'library') pageTitle($('#viewTitle').textContent);
  $('#selArchive').textContent = tr(S.coll && S.coll.type === 'archive' ? 'Scoate din arhivă' : 'Arhivează');
  $('#albTools').hidden = !(S.coll && S.coll.type === 'album');
}
const setViewCount = n => { $('#viewCount').textContent = n === null || n === undefined ? '' : poze(n); if ($('#viewCount').textContent) announce($('#viewTitle').textContent + ': ' + $('#viewCount').textContent); };
function renderActive() {
  const chips = [], mk = (label, fn) => { const b = el('button', 'chip on', label + ' ✕'); b.onclick = fn; return b; };
  if (S.geo && S.geo.fromMap && S.view === 'library') { const b = el('button', 'chip', '↩ ' + tr('Hartă')); b.onclick = enterMap; chips.push(b); }
  if (S.stack) { chips.push(mk(tr('Stivă: ' + S.stack.n + ' poze'), () => { S.stack = null; renderActive(); refilter(); })); const d = el('button', 'chip', tr('Desface stiva')); d.onclick = stackDissolve; chips.push(d); }
  if (S.kind) chips.push(mk('Tip: ' + (S.kind === 'video' ? 'videoclipuri' : 'poze'), () => { S.kind = null; renderActive(); renderLib(true); refilter(); }));
  if (S.tag) chips.push(mk('Etichetă: #' + S.tag, () => { S.tag = null; renderActive(); renderLib(); refilter(); }));
  if (S.person) chips.push(mk('Persoană: ' + S.person.name, () => { S.person = null; renderPeople(); renderActive(); renderLib(true); refilter(); }));
  if (S.folder) chips.push(mk('Folder: ' + S.folder.label, () => { S.folder = null; markTree(); loadColl(); refilter(); }));
  if (S.df || S.dt) chips.push(mk('Perioadă: ' + S.dlabel, () => { S.df = S.dt = S.dlabel = ''; loadColl(); refilter(); }));
  if (S.geo) chips.push(mk('Locație: ' + S.geo.label, () => { S.geo = null; renderActive(); refilter(); }));
  if (S.place) chips.push(mk('Locație: ' + S.place.label, () => { S.place = null; renderActive(); refilter(); }));
  if (S.t0 !== null) chips.push(mk('Eveniment: ' + S.tlabel, () => { S.t0 = S.t1 = null; S.tlabel = ''; loadColl(); refilter(); }));
  $('#actBar').replaceChildren(...chips); $('#actBar').hidden = !chips.length; $('#btnSave').hidden = !hasSpec(); renderViewTitle(); renderSaved();
}
async function loadColl() {
  try {
    const r = await api('/api/albums'); S.albums = r.albums;
    if (S.coll && S.coll.type === 'album' && !r.albums.find(a => a.id === S.coll.id)) { S.coll = null; refilter(); }
    const aid = S.coll && S.coll.type === 'album' ? S.coll.id : null;
    $('#navAlbums').replaceChildren(
      ...r.albums.map(a => navItem('folder', a.name, a.count, aid === a.id, () => { S.coll = aid === a.id ? null : { type: 'album', id: a.id, name: a.name }; if (S.coll) { S.kind = null; clearLoc(); clearEvent(); } loadColl(); refilter(); })),
      navItem('plus', 'Album nou', null, false, async () => { const n = await askText('Numele albumului:', { ok: 'Creează' }); if (!n) return;
        try { await impPost('/api/albums', { name: n.trim() }); loadColl(); } catch (e) { toast(e.message, 5000); } }));
    $('#selAlbumDel').hidden = aid === null; $('#albZip').href = aid ? `/api/albums/${aid}/zip` : '#';
    renderLib(true); renderActive();
  } catch (e) {}
}
$('#albRename').onclick = async () => { const n = await askText('Nume nou pentru album:', { value: S.coll.name, ok: 'Redenumește' }); if (!n) return;
  try { await api(`/api/albums/${S.coll.id}`, { method: 'PATCH', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name: n.trim() }) }); S.coll.name = n.trim(); loadColl(); } catch (e) { toast(e.message, 5000); } };
$('#albDelete').onclick = async () => { if (!await ask({ body: `Ștergi albumul „${S.coll.name}”? Pozele rămân în bibliotecă.`, ok: 'Șterge', danger: true })) return;
  await api(`/api/albums/${S.coll.id}`, { method: 'DELETE' }); S.coll = null; loadColl(); refilter(); };
$('#albExport').onclick = async () => { const f = await askText(`Exportă albumul „${S.coll.name}” (copii ale fișierelor originale).\nFolderul în care se creează subfolderul albumului:`, { ok: 'Exportă' }); if (!f) return;
  try { await impPost(`/api/albums/${S.coll.id}/export`, { folder: f.trim() }); toast('Export pornit…', 0); watchExport(); } catch (e) { toast(e.message, 6000); } };
async function watchExport() {
  try { const s = await api('/api/export/status');
    if (s.running) { toast(`Export „${s.album}”: ${s.done}/${s.total}…`, 0); setTimeout(watchExport, 800); }
    else toast(s.error ? 'Export eșuat: ' + s.error : `Export terminat: ${poze(s.copied)} în ${s.folder}` + (s.missing ? ` (${s.missing} lipsă)` : ''), 7000);
  } catch (e) {}
}
// selector de album (promisiune: id album sau null)
function pickAlbum(title = 'Adaugă la album') {
  return new Promise(async resolve => {
    const ov = $('#albPick'), list = $('#albPickList'); let done = false;
    const fin = v => { if (done) return; done = true; ov.classList.remove('open'); resolve(v); };
    ov.querySelector('.mh b').textContent = title;
    try { const r = await api('/api/albums'); S.albums = r.albums;
      list.replaceChildren(...(r.albums.length ? r.albums.map(a => { const b = el('button', 'btn', `${a.name} · ${a.count}`); b.onclick = () => fin(a.id); return b; }) : [el('div', 'sub', 'Nu ai albume încă. Creează unul mai jos.')]));
    } catch (e) {}
    $('#albPickNew').value = ''; ov.classList.add('open');
    $('#albPickClose').onclick = () => fin(null); ov.onclick = e => { if (e.target === ov) fin(null); };
    $('#albPickCreate').onclick = async () => { const n = $('#albPickNew').value.trim(); if (!n) return;
      try { fin((await impPost('/api/albums', { name: n })).id); } catch (e) { toast(e.message, 5000); } };
  });
}
$('#btnAlbAdd').onclick = async () => { const it = S.items[S.cur]; if (!it) return; const id = await pickAlbum(); if (id === null) return;
  await impPost(`/api/albums/${id}/items`, { ids: [it.id] }); applyDetail(it); loadColl(); toast('Adăugată în album.'); };

// ---------- selecție multiplă + acțiuni în masă ----------
const selItems = () => S.items.filter(i => S.sel.has(i.id));
function updateSel() {
  const n = S.sel.size, tr = S.view === 'trash';
  $('#selBar').classList.toggle('show', !tr && (n > 0 || S.selMode)); $('#trBar').classList.toggle('show', tr && (n > 0 || S.selMode));
  $('#selCount').textContent = `${n} selectate`; $('#trCount').textContent = `${n} selectate`; $('#trSelMode').classList.toggle('pri', S.selMode);
  $('#btnSel').classList.toggle('pri', S.selMode); grid.classList.toggle('selmode', S.selMode);
  // Doar cardurile randate pot fi actualizate
  S.items.forEach(it => {
    if (it._el && it._rendered) {
      it._el.classList.toggle('sel', S.sel.has(it.id));
      it._el.setAttribute('aria-label', altOf(it) + (S.sel.has(it.id) ? ' — selectată' : ''));
    }
  });
  const fav = n > 0 && selItems().every(i => i.fav); $('#selFav').textContent = fav ? '♡ Scoate din favorite' : '♥ Favorite';
}
function clearSel(exit = true) { S.sel.clear(); S.lastSel = null; if (exit) S.selMode = false; updateSel(); }
function cardClick(it, e) {
  // Folosește index-ul cache-uit pentru performanță
  const idx = it._virtualIndex !== undefined ? it._virtualIndex : S.items.indexOf(it);
  if (!(S.selMode || e.ctrlKey || e.metaKey || e.shiftKey)) return openLb(idx);
  e.preventDefault(); S.selMode = true;
  if (e.shiftKey && S.lastSel !== null) { const [a, b] = [Math.min(S.lastSel, idx), Math.max(S.lastSel, idx)]; S.items.slice(a, b + 1).forEach(i => S.sel.add(i.id)); }
  else { S.sel.has(it.id) ? S.sel.delete(it.id) : S.sel.add(it.id); S.lastSel = idx; }
  updateSel();
}
$('#btnSel').onclick = () => { if (S.selMode) clearSel(); else { S.selMode = true; updateSel(); } };
$('#selClear').onclick = () => clearSel(); $('#selAll').onclick = () => { S.items.forEach(i => S.sel.add(i.id)); updateSel(); };
$('#selStack').onclick = () => stackSelected();
$('#selArchive').onclick = () => { const its = selItems(); if (its.length) setArchive(its, !(S.coll && S.coll.type === 'archive')); };
$('#selFav').onclick = () => { const its = selItems(); if (its.length) setFav(its, !its.every(i => i.fav)).then(updateSel); };
async function refreshCardTags(its) {
  await Promise.all(its.slice(0, 120).map(async it => { try { const d = await api('/api/photo/' + it.id); it.tags = d.tags.slice(0, 3); it.ntags = d.tags.length; fillTags(it); } catch (e) {} }));
}
async function bulkTag(action) {
  const its = selItems(); if (!its.length) return;
  const tag = await askText(action === 'add' ? `Etichetă de adăugat la ${poze(its.length)}:` : `Etichetă de scos de la ${poze(its.length)}:`, { ok: action === 'add' ? 'Adaugă' : 'Scoate' }); if (!tag) return;
  try { await impPost('/api/bulk/tags', { ids: its.map(i => i.id), tag: tag.trim(), action }); await refreshCardTags(its); toast(action === 'add' ? 'Etichetă adăugată.' : 'Etichetă scoasă.'); }
  catch (e) { toast(e.message, 5000); }
}
// „47.1585, 27.6014”, „-3.2, 55.9” nu, dar și „55.94901° N, 3.20009° V” (N/S, E/V/W; V = vest). Fără litere: latitudine, longitudine. null = invalid.
function parseLatLon(str) {
  const re = /([NSEVW])?\s*(-?\d+(?:\.\d+)?)\s*[°º]?\s*([NSEVW])?/gi, found = []; let rest = str, m;
  while ((m = re.exec(str))) { found.push({ n: +m[2], h: (m[1] || m[3] || '').toUpperCase() }); rest = rest.replace(m[0], ' '); }
  if (found.length !== 2 || rest.replace(/[,;\s]/g, '')) return null;
  const isLat = h => h === 'N' || h === 'S', isLon = h => h === 'E' || h === 'W' || h === 'V';
  let [a, b] = found;
  if (a.h || b.h) { if (isLon(a.h) && isLat(b.h)) [a, b] = [b, a]; if (!isLat(a.h) || !isLon(b.h)) return null; }
  const val = (x, neg) => x.h ? Math.abs(x.n) * (neg.includes(x.h) ? -1 : 1) : x.n;
  const lat = val(a, 'S'), lon = val(b, 'WV');
  return lat >= -90 && lat <= 90 && lon >= -180 && lon <= 180 ? { lat, lon } : null;
}
// Scrie data/locația în EXIF-ul fișierelor (doar admin; JPEG, WebP, TIFF). Câmp gol = neschimbat.
async function editMeta(its) {
  if (!its.length) return;
  const r = await ask({ title: `Dată și locație pentru ${poze(its.length)}`, body: `Se modifică ORIGINALELE: ${fisiere(its.length)} (JPEG, WebP, TIFF); nu se poate anula. Câmp gol = neschimbat.`, ok: 'Scrie în fișiere', fields: [
    { name: 'd', label: 'Data și ora (AAAA-LL-ZZ HH:MM)', required: false, validate: v => (/^\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}(:\d{2})?$/.test(v) && +v.slice(0, 4) >= 1900 && +v.slice(0, 4) <= 2100 ? '' : 'Format: AAAA-LL-ZZ HH:MM, anii 1900–2100.') },
    { name: 'g', label: 'Locația: latitudine, longitudine', hint: 'ex. 47.1585, 27.6014 sau 55.94901° N, 3.20009° V', required: false, validate: v => (parseLatLon(v) ? '' : 'Coordonate invalide.') }] });
  if (!r) return; const d = r.d, g = r.g;
  const body = { ids: its.map(i => i.id) };
  if (d.trim()) body.taken = d.trim().replace(' ', 'T');
  if (g.trim()) { const c = parseLatLon(g.trim()); if (!c) return toast('Coordonate invalide.', 5000); body.lat = c.lat; body.lon = c.lon; }
  if (!body.taken && body.lat === undefined) return;
  try {
    const r = await impPost('/api/bulk/meta', body);
    toast(r.failed.length ? `Actualizate: ${poze(r.ok)} · eșuate: ${r.failed.length} (${r.failed[0].reason})` : `Actualizate: ${poze(r.ok)}.`, r.failed.length ? 7000 : 3000);
    refilter();
  } catch (e) { toast(e.message, 5000); }
}
$('#selMeta').onclick = () => editMeta(selItems()); $('#btnMeta').onclick = () => { const it = S.items[S.cur]; if (it) editMeta([it]); };
$('#selTagAdd').onclick = () => bulkTag('add'); $('#selTagDel').onclick = () => bulkTag('remove');
$('#selAlbum').onclick = async () => { const its = selItems(); if (!its.length) return; const id = await pickAlbum(`Adaugă ${poze(its.length)} la album`); if (id === null) return;
  try { const r = await impPost(`/api/albums/${id}/items`, { ids: its.map(i => i.id) }); toast(`Adăugate în album: ${poze(r.added)}.`); loadColl(); } catch (e) { toast(e.message, 5000); } };
$('#selAlbumDel').onclick = async () => { const its = selItems(); if (!its.length || !S.coll || S.coll.type !== 'album') return;
  await impPost(`/api/albums/${S.coll.id}/items/remove`, { ids: its.map(i => i.id) }); loadColl(); clearSel(false); refilter(); };
$('#selExclude').onclick = async () => { const its = selItems(); if (!its.length || !await delAsk(its.length, poze(its.length))) return;
  try { const r = await impPost('/api/bulk/delete', { ids: its.map(i => i.id) }); clearSel(false);
    if (r.failed && r.failed.length) refilter(); else {
      // Doar elimină cardurile randate
      its.forEach(it => {
        if (it._el && it._rendered) it._el.remove();
      });
      const removed = new Set(its);   // Set: `includes` pe listă ar fi O(n·m) la „selectează tot” pe zeci de mii de poze
      S.items = S.items.filter(i => !removed.has(i));
      S.items.forEach((item, idx) => { item._virtualIndex = idx; });
      if (S.mode === 'gallery' && S.total !== null) { S.total = Math.max(0, S.total - its.length); setViewCount(S.total); }   // contorul din antet nu rămâne cel vechi
      layoutRelayout();
    }
    refreshStatus(); loadColl(); delResultToast(r); }
  catch (e) { toast(e.message, 5000); } };

