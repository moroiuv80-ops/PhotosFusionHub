// ---------- coș: galerie proprie, cu lightbox și butoane înainte/înapoi ----------
const TR = { offset: 0, total: 0, bytes: 0, days: 30, loading: false };
function updateTrashLabels() { renderLib(); }
function trashInfo() {
  $('#trInfo').textContent = TR.total ? `${TR.total.toLocaleString(LOCALE)} fișiere · ${fmtSize(TR.bytes)} · ${TR.days > 0 ? 'se șterg definitiv după ' + TR.days + ' zile' : 'nu se golesc automat'}` : 'gol';
  $('#trEmpty').disabled = !TR.total; updateTrashLabels();
}
const VIEW_NAMES = { trash: 'Coș', events: 'Evenimente', space: 'Spațiu', people: 'Persoane', map: 'Hartă' };
function setView(v) {
  S.view = v; pageTitle(v === 'library' ? $('#viewTitle').textContent : tr(VIEW_NAMES[v] || v)); if (v !== 'library') announce(tr(VIEW_NAMES[v] || v)); if (v !== 'library') { layoutOff(); tlSync(); $('#memories').hidden = true; } $('#searchPanel').hidden = v !== 'library'; $('#trashBar').hidden = v !== 'trash'; $('#evBar').hidden = v !== 'events';
  $('#spaceView').hidden = v !== 'space'; $('#peopleView').hidden = v !== 'people'; $('#mapView').hidden = v !== 'map'; grid.hidden = v === 'space' || v === 'people' || v === 'map'; if (v !== 'library') $('#stats').classList.remove('show');
}
function enterTrash() {
  if (S.view === 'trash') return;
  layoutOff(); // Curăță virtualizarea la schimbarea vizualizării
  clearSel(); closeLb(); hidePill(); showEmpty(''); setView('trash');
  S.items = []; grid.replaceChildren(); window.scrollTo({ top: 0 }); updateTrashLabels(); trashLoad(true);
}
function leaveView() {
  if (S.view === 'library') return;
  layoutOff(); // Curăță starea de virtualizare
  clearSel(); closeLb(); setView('library'); showEmpty(''); S.items = []; grid.replaceChildren();
  $('#spaceView').replaceChildren(); $('#peopleView').replaceChildren(); $('#mapView').replaceChildren(); MAP.cv = null; updateTrashLabels(); refilter();
}
function makeTrashCard(it) {
  const c = el('div', 'card'), th = el('div', 'thumb'), img = el('img');
  img.loading = 'lazy'; img.decoding = 'async'; img.alt = it.name; img.src = `/api/trash/${it.id}/thumb`; fadeIn(img); th.appendChild(img);
  if (it.kind === 'video') th.appendChild(el('div', 'vbadge', 'video'));
  const b = el('div', 'score', it.days_left === null ? 'în coș' : `${it.days_left} zile`); b.title = it.days_left === null ? 'Rămâne până golești coșul' : `Se șterge definitiv în ${it.days_left} zile`; th.appendChild(b);
  const chk = el('div', 'chk'); chk.innerHTML = ic('check'); th.appendChild(chk);
  const m = el('div', 'meta'); m.append(el('h4', '', it.name), el('div', 'date', `șters ${it.date} · ${it.reason}`), el('div', 'date', it.rel));
  c.append(th, m); c.onclick = e => cardClick(it, e); it._el = c; kbCard(c, it.name); if (S.sel.has(it.id)) c.classList.add('sel'); return c;
}
async function trashLoad(reset) {
  if (S.view !== 'trash' || TR.loading) return;
  if (reset) { TR.offset = 0; S.items = []; grid.replaceChildren(); } else if (TR.offset >= TR.total) return;
  TR.loading = true;
  try {
    const r = await api(`/api/trash?offset=${TR.offset}&limit=60`); if (S.view !== 'trash') return;
    TR.total = r.total; TR.bytes = r.bytes; TR.days = r.days; TR.offset += 60;
    const frag = document.createDocumentFragment(); r.items.forEach(it => { S.items.push(it); frag.appendChild(makeTrashCard(it)); }); grid.appendChild(frag);
    trashInfo(); showEmpty(r.total ? '' : 'Coșul e gol', 'Fișierele pe care le ștergi apar aici și pot fi restaurate.');
  } catch (e) { toast(e.message, 5000); } finally { TR.loading = false; }
}
// lightbox pentru coș: aceleași butoane „înapoi/înainte” și săgeți de la tastatură ca în galerie
function openTrashLb(i) {
  if (i < 0 || i >= S.items.length) return; S.cur = i; const it = S.items[i];
  $('#lbSide').hidden = true; $('#lbSideTrash').hidden = false; $('#lb').classList.add('open'); lbShow(it);
  $('#ltTitle').textContent = it.name; $('#ltDate').textContent = 'șters ' + it.date; $('#ltPos').textContent = `${i + 1} / ${S.items.length}${TR.total > S.items.length ? ' (din ' + TR.total + ')' : ''}`;
  $('#ltLeft').textContent = it.days_left === null ? 'rămâne până golești coșul' : `se elimină definitiv în ${it.days_left} zile`;
  $('#ltLoc').textContent = it.rel; $('#ltSize').textContent = fmtSize(it.size); $('#ltReason').textContent = it.reason;
  if (i >= S.items.length - 4) trashLoad(false);                       // încarcă din timp următoarele elemente
}
function trashRemoveLocal(ids) {
  const set = new Set(ids), gone = S.items.filter(i => set.has(i.id)); gone.forEach(i => i._el && i._el.remove()); TR.bytes = Math.max(0, TR.bytes - gone.reduce((s, i) => s + (i.size || 0), 0)); S.items = S.items.filter(i => !set.has(i.id));
  TR.total = Math.max(0, TR.total - ids.length); TR.offset = Math.max(0, TR.offset - ids.length); S.sel.clear(); updateSel(); refreshStatus();
  S.items.length || TR.total ? 0 : showEmpty('Coșul e gol', 'Fișierele pe care le ștergi apar aici și pot fi restaurate.'); trashInfo();
}
async function trashRestore(ids) {
  try { const r = await impPost('/api/trash/restore', { ids });
    if (r.failed.length || r.missing) { toast(`${r.restored} restaurate, ${r.failed.length + r.missing} eșuate.`, 7000); trashLoad(true); } else { trashRemoveLocal(ids); toast(`${r.restored} restaurate${r.scan_started ? '; se reindexează…' : ''}`, 6000); }
    return true; } catch (e) { toast(e.message, 6000); return false; }
}
async function trashPurge(ids, text) {
  if (!await ask({ body: text + '\nAceastă acțiune NU se poate anula.', ok: 'Șterge definitiv', danger: true })) return false;
  try { const r = await impPost('/api/trash/purge', { ids }); if (ids) trashRemoveLocal(ids); else trashLoad(true); toast(`${r.purged} fișiere șterse definitiv.`); return true; }
  catch (e) { toast(e.message, 6000); return false; }
}
const trSel = () => S.items.filter(i => S.sel.has(i.id));
$('#trBack').onclick = leaveView; $('#trSelMode').onclick = () => { if (S.selMode) clearSel(); else { S.selMode = true; updateSel(); } };
$('#trDone').onclick = () => clearSel(); $('#trAll').onclick = () => { S.items.forEach(i => S.sel.add(i.id)); updateSel(); };
$('#trRestore').onclick = () => { const its = trSel(); if (its.length) trashRestore(its.map(i => i.id)); };
$('#trPurge').onclick = () => { const its = trSel(); if (its.length) trashPurge(its.map(i => i.id), `Ștergi DEFINITIV ${its.length} fișiere din coș?`); };
const emptyTrash = () => { const n = (S.st && S.st.trash && S.st.trash.count) || TR.total; if (n) trashPurge(null, `Golești tot coșul? ${n.toLocaleString(LOCALE)} fișiere vor fi șterse DEFINITIV.`); };
$('#trEmpty').onclick = emptyTrash; $('#btnTrash').onclick = () => { closeDash(); enterTrash(); };
$('#ltRestore').onclick = async () => { const it = S.items[S.cur]; if (!it) return; const i = S.cur; if (await trashRestore([it.id]) && S.view === 'trash' && !S.items.includes(it)) { if (S.items.length) openTrashLb(Math.min(i, S.items.length - 1)); else closeLb(); } };
$('#ltPurge').onclick = async () => { const it = S.items[S.cur]; if (!it) return; const i = S.cur; if (await trashPurge([it.id], `Ștergi DEFINITIV „${it.name}”?`) && !S.items.includes(it)) { if (S.items.length) openTrashLb(Math.min(i, S.items.length - 1)); else closeLb(); } };

// ---------- setări (indexare și automatizare) ----------
function renderSettings(st) {
  if (!st) return;
  const tr = S.st && S.st.trash; if (tr) $('#trashInfo').textContent = tr.count ? `Coș: ${tr.count.toLocaleString(LOCALE)} fișiere · ${fmtSize(tr.bytes)}` : 'Coșul e gol.';
  $('#setPlug').checked = st.plugged_only; $('#setPlugInfo').textContent = st.battery ? `(acum: ${st.battery.plugged ? 'la priză' : 'pe baterie'}, ${st.battery.percent}%)` : '(nu am detectat baterie)';
  $('#setLow').checked = st.low_priority; $('#setYield').checked = st.yield_to_user; $('#setWatch').checked = st.watch; $('#setWatch').disabled = !st.watch_available;
  if (document.activeElement !== $('#setSched')) $('#setSched').value = st.schedule || '';
  const ew = document.querySelector(`input[name=embedWhen][value=${st.embed_when}]`); if (ew) ew.checked = true;
  $('#embedNight').hidden = st.embed_when !== 'night';
  if (document.activeElement !== $('#setEmbFrom')) $('#setEmbFrom').value = st.embed_from || '';
  if (document.activeElement !== $('#setEmbUntil')) $('#setEmbUntil').value = st.embed_until || '';
  $('#setWatchInfo').textContent = !st.watch_available ? '(pachetul „watchdog” nu e instalat)' : st.watch ? (st.watching ? '— activ' + (st.watch_pending ? ', modificări în așteptare' : '') : '— nu pot urmări folderele') : '';
  const dm = document.querySelector(`input[name=delMode][value=${st.delete_mode}]`); if (dm) dm.checked = true;
  if (document.activeElement !== $('#setDays')) $('#setDays').value = st.trash_days;
  document.querySelectorAll('.delTxt').forEach(e => { e.textContent = st.delete_mode === 'trash' ? 'Mută în coș' : 'Elimină din bibliotecă'; });
  $('#btnDel').title = st.delete_mode === 'trash' ? `Mută fișierul în coș (se șterge definitiv după ${st.trash_days > 0 ? st.trash_days + ' zile' : 'ce golești coșul'}).` : 'Scoate poza din bibliotecă. Fișierul de pe disc NU se șterge.';
  $('#dupSub').textContent = st.delete_mode === 'trash' ? '„Păstrează” mută celelalte copii în coș; le poți restaura, iar după perioada setată se șterg definitiv.' : 'Nimic nu se șterge de pe disc: „Păstrează” scoate doar celelalte copii din bibliotecă.';
  $('#setHeic').textContent = st.heic ? 'Suport HEIC/HEIF (iPhone): activ.' : 'Suport HEIC/HEIF: inactiv (instalează „pillow-heif”).';
}
async function saveSetting(body) { try { renderSettings(await impPost('/api/settings', body)); } catch (e) { toast(e.message, 6000); refreshStatus(); } }
$('#setLow').onchange = () => saveSetting({ low_priority: $('#setLow').checked });
$('#setYield').onchange = () => saveSetting({ yield_to_user: $('#setYield').checked });
$('#setPlug').onchange = () => saveSetting({ plugged_only: $('#setPlug').checked });
$('#setWatch').onchange = () => saveSetting({ watch: $('#setWatch').checked });
$('#setSched').onchange = () => saveSetting({ schedule: $('#setSched').value });
document.querySelectorAll('input[name=embedWhen]').forEach(r => { r.onchange = () => saveSetting({ embed_when: r.value }); });
$('#setEmbFrom').onchange = () => saveSetting({ embed_from: $('#setEmbFrom').value });
$('#setEmbUntil').onchange = () => saveSetting({ embed_until: $('#setEmbUntil').value });
document.querySelectorAll('input[name=delMode]').forEach(r => { r.onchange = () => saveSetting({ delete_mode: r.value }); });
$('#setDays').onchange = () => saveSetting({ trash_days: Math.max(0, Math.min(3650, +$('#setDays').value || 0)) });

// ---------- calibrare prag duplicate ----------
$('#dupCalBtn').onclick = async () => {
  const box = $('#dupCal'); box.hidden = false; box.textContent = 'Se calculează (câteva secunde)…';
  try { renderCal(await api('/api/duplicates/calibration')); } catch (e) { box.textContent = e.message; }
};
function renderCal(r) {
  const box = $('#dupCal'); box.replaceChildren();
  if (!r.sampled || !r.hist.length) { box.textContent = 'Prea puține poze pentru calibrare.'; return; }
  box.append(el('div', 'sub', `Pentru ${r.sampled.toLocaleString(LOCALE)} poze din ${r.n.toLocaleString(LOCALE)}: scorul celui mai apropiat vecin (copiile identice sunt excluse).`));
  const max = Math.max(...r.hist.map(h => h.count), 1);
  r.hist.filter(h => h.from >= 0.70).forEach(h => { const row = el('div', 'hbar'), bar = el('i'); bar.style.width = Math.max(2, Math.round(260 * h.count / max)) + 'px'; row.append(el('span', '', h.from.toFixed(2) + '–' + (h.from + 0.02).toFixed(2)), bar, el('span', '', h.count)); box.appendChild(row); });
  box.append(el('div', 'sub', 'Poze cu un vecin cel puțin la scorul: ' + r.above.map(a => `≥${a.threshold.toFixed(2)}: ~${a.photos_est.toLocaleString(LOCALE)}`).join(' · ')));
  if (r.examples.length) box.append(el('div', 'sub', 'Perechi-exemplu la scoruri diferite. Alege pragul de la care perechile ți se par „aceeași poză”:'));
  r.examples.forEach(e => { const row = el('div', 'calpair'), a = el('img'), b = el('img'), use = el('button', 'btn sm', `Folosește pragul ${Math.max(0.70, Math.min(0.99, Math.floor(e.score * 100) / 100)).toFixed(2)}`);
    a.src = '/api/thumb/' + e.a; b.src = '/api/thumb/' + e.b; a.loading = b.loading = 'lazy';
    use.onclick = () => { const v = Math.max(0.70, Math.min(0.99, Math.floor(e.score * 100) / 100)); $('#dupThr').value = v; $('#dupThrV').textContent = v.toFixed(2); };
    row.append(a, b, el('b', 'mono', 'scor ' + e.score.toFixed(3)), use); box.appendChild(row); });
}

// ---------- test de viteză ----------
function renderBench(s) {
  const out = $('#benchOut'); $('#benchRun').disabled = s.running;
  if (s.running) { out.textContent = s.phase; return; }
  if (s.error) { out.textContent = s.error; return; }
  if (!s.result) { out.textContent = ''; return; }
  const r = s.result, lines = [`${r.n} poze · decodare ${r.decode_ms} ms/poză (${r.workers} thread-uri) · ${r.device || '—'}`];
  r.runs.forEach(x => { lines.push(`tokens=${x.tokens}${x.current ? ' (curent)' : ''}: model ${x.embed_ms} ms/poză → ${x.imgs_per_s} poze/s · 1.000: ${x.eta['1000']} · 10.000: ${x.eta['10000']} · 50.000: ${x.eta['50000']}`);
    if (x.fid) lines.push(`   ↳ față de tokens=${x.ref_tokens}: similaritate medie ${x.fid.cos_mean} (min ${x.fid.cos_min})` + (x.fid.overlap === null ? '' : `, vecini apropiați comuni ${Math.round(x.fid.overlap * 100)}%`)); });
  const cur = r.runs.find(x => x.current), fast = r.runs.find(x => !x.current);
  if (cur && fast && fast.imgs_per_s > cur.imgs_per_s * 1.3) lines.push(`Cu IMAGE_SOFT_TOKENS=${fast.tokens} indexarea ar fi de ~${(fast.imgs_per_s / cur.imgs_per_s).toFixed(1)}× mai rapidă, cu mai puține detalii în embedding.`);
  out.textContent = lines.join('\n'); out.style.whiteSpace = 'pre-wrap';
}
async function watchBench() { try { const s = await api('/api/benchmark/status'); renderBench(s); if (s.running) setTimeout(watchBench, 1200); } catch (e) {} }
$('#benchRun').onclick = async () => { try { await impPost('/api/benchmark', { n: +$('#benchN').value || 16 }); watchBench(); } catch (e) { toast(e.message, 7000); } };

// ---------- stare periodică ----------
function updateVideoUI(s) {
  const has = !!(s.kinds && s.kinds.video > 0);
  $('#vidWrap').hidden = !has; $('#vidInc').checked = has && S.video;
  if (!has && S.kind === 'video') { S.kind = null; renderActive(); }
  renderLib();
}
$('#vidInc').onchange = () => {
  S.video = $('#vidInc').checked; try { localStorage.setItem('pfh_video', S.video ? '1' : '0'); } catch (e) {}
  if (S.mode === 'search' || S.q || S.sim) runSearch();
};
// Serverul căzut nu mai e invizibil: punctul de stare devine roșu și, o singură dată, apare un mesaj (și unul la revenire).
let linkLost = false;
function linkDown(e) {
  if (e && e.status && e.status < 500) return;   // 4xx = serverul răspunde; 401 îl tratează api()
  const dot = $('#mDot'), m = 'Serverul nu răspunde'; dot.className = 'dot err'; dot.title = m; dot.setAttribute('aria-label', m);
  if (!linkLost) { linkLost = true; toast('Conexiunea cu serverul s-a pierdut. Se reîncearcă automat.', 6000); }
}
function linkUp() { if (linkLost) { linkLost = false; toast('Conexiunea cu serverul a revenit.'); } }
async function refreshStatus() {
  let s; try { s = await api('/api/status'); } catch (e) { linkDown(e); return; } linkUp();
  const prev = S.st; S.st = s; const sc = s.scan;
  const dot = $('#mDot');                                  // un singur punct de stare; textul e în tooltip (și în Panou)
  const msg = s.model_ready ? 'EmbeddingGemma 2: gata (local' + (s.offline ? ', offline)' : ')')
    : s.model_error ? 'Model: eroare — ' + s.model_error : 'Model: se încarcă…';
  dot.className = 'dot' + (s.model_ready ? ' ok' : s.model_error ? ' err' : ''); dot.title = msg; dot.setAttribute('aria-label', msg);
  $('#sModel').textContent = s.model_name; $('#sModelSub').textContent = tr(s.model_ready ? (s.offline ? 'încărcat · mod offline' : 'încărcat') : (s.model_error ? 'eroare' : 'se încarcă…')) + ' · ' + tr(`ONNX Runtime · vision ${s.soft_tokens} tokeni`);
  $('#sDim').textContent = s.dim + ' dim.'; $('#sVec').textContent = (s.embedded ?? s.indexed).toLocaleString(LOCALE) + (s.pending_embed > 0 ? ` · ${s.pending_embed.toLocaleString(LOCALE)} în analiză` : ''); $('#sRam').textContent = s.rss_mb ? s.rss_mb + ' MB' : 'n/d';
  const L = s.library; $('#libStats').textContent = `${L.user_tags} etichete manuale · ${L.favorites} favorite · ${L.albums} albume · ${L.suppressed} automate șterse · ${L.excluded} excluse · ${L.backups} backup-uri`;
  updateVideoUI(s); liveGallery(s); renderSettings(s.settings); updateTrashLabels();
  const emb = sc.phase === 'indexing', fc = sc.phase === 'faces', tot = fc ? sc.faces_total : emb ? sc.embed_total : sc.total, dn = fc ? sc.faces_done : emb ? sc.embed_done : sc.done;   // două faze: adăugare în bibliotecă, apoi analiză
  const pct = tot ? Math.round(100 * dn / tot) :(sc.phase === 'done' ? 100 : 0);
  $('#scanBar').style.width = pct + '%'; $('#btnStop').hidden = !sc.running; $('#btnScan').disabled = sc.running;
  // etape separate: fețele (dacă sunt activate) și vectorii pentru căutare; câte poze nu sunt încă căutabile
  const set = s.settings || {}, back = s.pending_embed || 0;
  $('#btnFaces').hidden = !(set.faces && set.faces_models); $('#btnFaces').disabled = sc.running;
  $('#btnEmbed').disabled = sc.running || !back;
  const bl = $('#scanBacklog'); bl.hidden = !back;
  bl.textContent = back ? `${back.toLocaleString(LOCALE)} poze nu sunt încă căutabile după conținut${set.embed_when === 'night' ? ` — se indexează noaptea (${set.embed_from}${set.embed_until ? '–' + set.embed_until : ''})` : set.embed_when === 'manual' ? ' — pornește „Indexează pentru căutare”' : ''}.` : '';
  $('#btnScanTxt').textContent = 'Scanează poze noi';
  const label = { idle: 'Inactiv', scanning: 'Se caută fișiere…', loading_model: 'Se încarcă modelul…', ingesting: sc.stopping ? 'Se oprește…' : 'Adaug pozele în bibliotecă…', indexing: sc.stopping ? 'Se oprește…' : (sc.paused ? (sc.paused_reason === 'baterie' ? 'Pauză (pe baterie)' : 'Pauză (calculatorul e folosit)') : 'Analizez pozele (vectori)…'), faces: sc.stopping ? 'Se oprește…' : 'Analizez fețele (persoane)…', fingerprint: 'Calculez amprente de conținut…', moves: 'Caut mutări/redenumiri…', done: 'Gata', stopped: 'Oprită', error: 'Eroare' }[sc.phase] || sc.phase;
  $('#scanStatus').textContent = label;
  $('#scanDetail').textContent = sc.error ? sc.error : tot ? `${dn.toLocaleString(LOCALE)}/${tot.toLocaleString(LOCALE)} · ${sc.speed} poze/s${sc.running && sc.eta != null ? ' · rămas ~' + fmtEta(sc.eta) : ''} · eșuate: ${sc.failed}` : (sc.phase === 'done' ? `Nimic nou de indexat · scoase din index: ${sc.removed}` : '—');
  if (!sc.error && (sc.moved || sc.dups || sc.excluded)) $('#scanDetail').textContent += ` · mutate/redenumite: ${sc.moved} · duplicate exacte: ${sc.dups} · excluse: ${sc.excluded}`;
  if (sc.running && !S.wasRunning) toast('Scanare pornită — poți folosi galeria în timp ce rulează.');
  if (S.wasRunning && !sc.running) { navReload(); loadPeople(); if (S.mode === 'gallery') softReload(); if (sc.error) toast(sc.error, 8000); else toast(sc.phase === 'stopped' ? 'Scanare oprită.' : 'Scanare terminată.'); }
  S.wasRunning = sc.running; frRender();
  if ($('#dash').classList.contains('open')) refreshLogs();
}
document.addEventListener('visibilitychange', () => { if (!document.hidden) refreshStatus(); });   // fila ascunsă nu interoghează serverul; la revenire se reîmprospătează o dată
setInterval(() => { if (document.hidden) return; refreshStatus(); if (IMP.active || $('#imp').classList.contains('open')) refreshImport(); if ($('#dup').classList.contains('open') && DUP.tab === 'near') refreshDup(); }, 1500);

// ---------- import structurat ----------
put('icX3', 'x', 20);
const IMP = { files: [], st: null, active: false, lastPhase: 'idle' };
const SKIP_LABEL = { library: 'Deja în bibliotecă (duplicate)', source: 'Duplicate în sursă', already: 'Deja importate anterior',
                     excluded: 'Excluse anterior de tine', unreadable: 'Ilegibile / corupte' };
const DATE_LABEL = { exif: 'cu dată din EXIF', file: 'cu data fișierului', none: 'fără dată (folderul „Fără dată”)' };
const radio = n => document.querySelector(`input[name=${n}]:checked`).value;
const show = (id, v) => { $(id).hidden = !v; };
function impOpen() { $('#imp').classList.add('open'); refreshImport(); }
function impClose() { $('#imp').classList.remove('open'); }
$('#btnImport').onclick = impOpen; $('#impClose').onclick = impClose;
$('#imp').addEventListener('click', e => { if (e.target.id === 'imp') impClose(); });
$('#impPick').onclick = () => $('#file').click();
$('#file').onchange = e => { IMP.files = [...e.target.files]; e.target.value = ''; $('#impPickInfo').textContent = IMP.files.length ? `${IMP.files.length} fișiere alese` : ''; };

async function uploadStaging(files) {
  const batch = [...crypto.getRandomValues(new Uint8Array(8))].map(b => b.toString(16).padStart(2, '0')).join('');
  for (let i = 0; i < files.length; i += 10) {
    const chunk = files.slice(i, i + 10), fd = new FormData();
    fd.append('batch', batch); fd.append('mtimes', JSON.stringify(chunk.map(f => f.lastModified)));
    chunk.forEach(f => fd.append('files', f));
    await api('/api/import/upload', { method: 'POST', body: fd });
    toast(`Încărcare ${Math.min(files.length, i + 10)}/${files.length}…`, 0);
  }
  $('#toast').classList.remove('show'); return batch;
}
$('#impAnalyze').onclick = async () => {
  fieldError($('#impSource'));
  const src = $('#impSource').value.trim(), body = { event: $('#impEvent').value.trim(), tags: $('#impTags').value.trim(),
    mode: radio('impMode'), nodate: radio('impNodate') };
  try {
    if (IMP.files.length && src) throw new Error('Alege fie fișiere, fie un folder sursă, nu ambele.');
    if (!IMP.files.length && !src) throw new Error('Alege fișiere sau scrie calea unui folder sursă.');
    $('#impAnalyze').disabled = true;
    if (IMP.files.length) body.batch = await uploadStaging(IMP.files); else body.source = src;
    await api('/api/import/plan', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    IMP.files = []; $('#impPickInfo').textContent = '';
  } catch (e) { fieldError($('#impSource'), e.message); }
  $('#impAnalyze').disabled = false; refreshImport();
};
const impPost = (url, body) => api(url, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body || {}) });
$('#impStop').onclick = async () => { await impPost('/api/import/cancel'); refreshImport(); };
$('#impBack').onclick = async () => { await impPost('/api/import/cancel'); refreshImport(); };
$('#impOk').onclick = async () => { await impPost('/api/import/cancel'); ['#impSource', '#impEvent', '#impTags'].forEach(i => { $(i).value = ''; }); impClose(); refreshImport(); };
$('#impRun').onclick = async () => {
  const st = IMP.st; let ok = false;
  if (st.mode === 'move' && !st.staging && !await ask({ body: 'Mutarea șterge fișierele originale din sursă, după ce fiecare copie e verificată.\nContinui?', ok: 'Continuă', danger: true })) return;
  try { await impPost('/api/import/run', { confirm_move: true }); } catch (e) { toast(e.message, 6000); }
  refreshImport();
};
const kv = (l, v, cls, tip) => { const d = el('div', 'kv' + (cls ? ' ' + cls : '')), a = el('span', '', l), b = el('b', '', v); if (tip) d.title = tip; d.append(a, b); return d; };

function renderImport(st) {
  IMP.st = st; const ph = st.phase;
  IMP.active = ['listing', 'analyzing', 'copying'].includes(ph);
  $('#impDest').textContent = st.dest_root + ' › An › An-Lună [Eveniment]';
  show('#impSetup', ph === 'idle' || ph === 'error'); show('#impProg', IMP.active); show('#impPrev', ph === 'ready'); show('#impDone', ph === 'done' || ph === 'cancelled');
  const msg = $('#impMsg'); msg.hidden = !(ph === 'error' && st.error); msg.textContent = st.error || '';
  if (IMP.active) {
    const pct = st.total ? Math.round(100 * st.done / st.total) : 0; $('#impBar').style.width = pct + '%';
    $('#impProgTitle').textContent = ph === 'listing' ? 'Caut fișiere…' : ph === 'analyzing' ? 'Analizez fișierele (hash, dată EXIF)…' : (st.mode === 'move' ? 'Mut fișierele…' : 'Copiez fișierele…');
    $('#impProgDetail').textContent = `${st.done.toLocaleString(LOCALE)}/${st.total.toLocaleString(LOCALE)}` + (ph === 'copying' ? ` · ${fmtSize(st.bytes_done)} / ${fmtSize(st.bytes_total)}` : '');
  }
  if (ph === 'ready') {
    const s = st.summary, box = $('#impPrevBody'); box.replaceChildren();
    box.append(kv('Fișiere găsite în sursă', s.found.toLocaleString(LOCALE)), kv('De importat', `${s.to_import.toLocaleString(LOCALE)} (${fmtSize(s.bytes)})`));
    Object.entries(s.skip).forEach(([k, n]) => box.append(kv('Sărite: ' + (SKIP_LABEL[k] || k), n, 'warn', (s.examples[k] || []).join(', '))));
    Object.entries(s.dates).forEach(([k, n]) => box.append(kv('Poze ' + (DATE_LABEL[k] || k), n)));
    const fl = el('div', 'flist'); s.folders.forEach(([f, n]) => { const r = el('div'); r.append(el('span', '', f + '/'), el('span', '', n)); fl.appendChild(r); });
    if (s.n_folders > s.folders.length) fl.appendChild(el('div', '', `…și încă ${s.n_folders - s.folders.length} foldere`));
    if (s.folders.length) { box.append(el('div', 'sub', 'Foldere destinație (în Importate):')); box.append(fl); }
    const run = $('#impRun'); run.disabled = !s.to_import;
    run.textContent = s.to_import ? `${st.mode === 'move' ? 'Mută' : 'Importă'} ${s.to_import.toLocaleString(LOCALE)} poze` : 'Nimic de importat';
    if (st.mode === 'move' && !st.staging) box.append(el('div', 'sub', 'Mod „Mută”: originalele se șterg după verificarea copiei.'));
  }
  if (ph === 'done' || ph === 'cancelled') {
    const r = st.result, box = $('#impDoneBody'); box.replaceChildren();
    $('#impDoneTitle').textContent = ph === 'done' ? 'Import terminat' : (r && r.cancelled ? 'Import oprit (parțial)' : 'Import anulat');
    if (r) {
      box.append(kv('Fișiere importate', `${r.copied.toLocaleString(LOCALE)} (${fmtSize(r.bytes)})`));
      if (st.mode === 'move') box.append(kv('Originale șterse din sursă', r.removed_sources));
      if (r.failed.length) { box.append(kv('Eșuate', r.failed.length, 'warn')); const fl = el('div', 'flist'); r.failed.slice(0, 15).forEach(([n, why]) => { const d = el('div'); d.append(el('span', '', n), el('span', '', why)); fl.appendChild(d); }); box.append(fl); }
      box.append(el('div', 'sub', r.scan_started ? 'Scanarea a pornit: pozele apar în galerie pe măsură ce sunt indexate.' : (r.copied ? 'O scanare rulează deja; pornește încă una după ce se termină.' : '')));
      if (r.manifest) box.append(el('div', 'sub mono', 'Jurnal: ' + r.manifest));
    }
  }
  if (IMP.lastPhase !== ph && ph === 'done') { refreshStatus(); if (S.mode === 'gallery') softReload(); }
  IMP.lastPhase = ph;
}
async function refreshImport() { try { renderImport(await api('/api/import/status')); } catch (e) {} }
$('#emptyBtn').hidden = true;

// ---------- utilizatori (doar administrator) ----------
const ROLE_RO = { admin: 'administrator', editor: 'editor', viewer: 'vizitator' };
async function loadUsers() {
  const box = $('#usersBox');
  const tab = $('#dtUtilizatori'), hide = () => { box.hidden = tab.hidden = true; if (tab.getAttribute('aria-selected') === 'true') dashTab('Stare'); };
  let r; try { r = await api('/api/users'); } catch (e) { hide(); return; }   // non-admin: secțiunea și tab-ul nu apar
  box.hidden = tab.hidden = false;
  $('#usersLan').textContent = r.lan_access ? '' : ' Accesul din rețea e oprit (LAN_ACCESS=0): conturile se vor folosi după activare.';
  const list = $('#userList');
  let live = []; try { live = (await api('/api/sessions')).sessions; } catch (e) {}
  if (!r.users.length) { list.replaceChildren(el('div', 'sub', 'Niciun cont. Fără conturi, accesul din rețea folosește doar parola comună (dacă există).')); return; }
  list.replaceChildren(...r.users.map(u => {
    const row = el('div', 'row'); row.style.cssText = 'gap:6px;flex-wrap:wrap;align-items:center';
    const name = el('b', '', u.username); name.style.flex = '1'; name.style.minWidth = '90px';
    const sel = el('select', 'field');
    r.roles.forEach(ro => { const o = el('option', '', ROLE_RO[ro] || ro); o.value = ro; sel.append(o); });
    sel.value = u.role;
    sel.onchange = async () => { try { await api(`/api/users/${u.id}`, { method: 'PATCH', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ role: sel.value }) }); toast('Rol actualizat', 2000); } catch (e) { toast(e.message); } loadUsers(); };
    const last = el('span', 'sub', u.last_login ? 'ultima: ' + new Date(u.last_login * 1000).toLocaleString() : 'niciodată');
    const act = (label, fn) => { const b = el('button', 'btn sm', label); b.type = 'button'; b.onclick = fn; return b; };
    const patch = async body => { let ok = true; try { await api(`/api/users/${u.id}`, { method: 'PATCH', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }); } catch (e) { ok = false; toast(e.message); } loadUsers(); return ok; };
    const ses = live.find(s => s.uid === u.id);
    if (ses) {
      const idle = Math.max(0, Math.round((Date.now() / 1000 - ses.last) / 60));
      last.textContent = `conectat de la ${ses.ip} · activ acum ${idle} min`;
    }
    row.append(name, sel, last,
      ...(ses ? [act('Deconectează', async () => { try { await api(`/api/sessions/${u.id}/revoke`, { method: 'POST' }); toast('Utilizator deconectat', 2000); } catch (e) { toast(e.message); } loadUsers(); })] : []),
      act(u.disabled ? 'Activează' : 'Dezactivează', () => patch({ disabled: !u.disabled })),
      act('Parolă nouă', async () => { const p = await askText(`Parolă nouă pentru ${u.username} (min. ${r.min_password} caractere):`, { type: 'password', ok: 'Schimbă', validate: v => (v.length < r.min_password ? `Minim ${r.min_password} caractere.` : '') }); if (p) patch({ password: p }).then(ok => { if (ok) toast('Parolă schimbată; sesiunile au fost închise', 3000); }); }),
      act('Șterge', async () => { if (!await ask({ body: `Ștergi utilizatorul „${u.username}"?`, ok: 'Șterge', danger: true })) return; try { await api(`/api/users/${u.id}`, { method: 'DELETE' }); } catch (e) { toast(e.message); } loadUsers(); }));
    if (u.disabled) name.style.opacity = '.5';
    return row;
  }));
}
$('#userForm').onsubmit = async e => {
  e.preventDefault(); fieldError($('#newUserName')); fieldError($('#newUserPw'));
  try {
    await api('/api/users', { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ username: $('#newUserName').value, password: $('#newUserPw').value, role: $('#newUserRole').value }) });
    $('#newUserName').value = $('#newUserPw').value = ''; toast('Utilizator creat', 2000);
  } catch (err) { fieldError($(/parol/i.test(err.message) ? '#newUserPw' : '#newUserName'), err.message); }
  loadUsers();
};

// butonul Dash e legat în panels.js (openDash, care apelează și loadUsers)

