// ---------- lightbox ----------
async function openLb(i) {
  if (S.view === 'trash') return openTrashLb(i);
  $('#lbSide').hidden = false; $('#lbSideTrash').hidden = true;
  if (i < 0 || i >= S.items.length) return; S.cur = i; const it = S.items[i];
  $('#lb').classList.add('open'); lbShow(it);
  $('#lbTitle').textContent = it.name; $('#lbId').textContent = (it.kind === 'video' ? '#VID-' : '#IMG-') + String(it.id).padStart(6, '0'); $('#lbDate').textContent = it.date;
  $('#btnDl').href = it.kind === 'video' ? `/api/video/${it.id}?dl=1` : `/api/image/${it.id}?dl=1`; lbHeart(it);
  const sim = $('#lbSim'); sim.classList.toggle('show', it.score !== undefined);
  if (it.score !== undefined) $('#lbSimV').textContent = (it.score * 100).toFixed(1) + '%  (' + it.score.toFixed(3) + ')';
  if (Z.slideshow.active) ssScheduleNext();
  try { const d = await api('/api/photo/' + it.id); if (S.items[S.cur] === it) fillDetail(it, d); } catch (e) {}
}
function lbHeart(it) {
  const b = $('#lbFav'); b.innerHTML = ic('heart', 18); b.classList.toggle('on', !!it.fav);
  const a = $('#lbArchive'), un = !!(S.coll && S.coll.type === 'archive'); a.innerHTML = ic('archive', 18); a.title = a.ariaLabel = tr(un ? 'Scoate din arhivă' : 'Arhivează');
}
function fillAlbums(it, d) {
  const box = $('#lbAlbums'); box.replaceChildren(...d.albums.map(a => { const s = el('span', 'tagb', a.name), b = el('button', '', '×'); b.title = 'Scoate din album';
    b.onclick = async () => { await impPost(`/api/albums/${a.id}/items/remove`, { ids: [it.id] }); applyDetail(it); loadColl(); }; s.appendChild(b); return s; }));
  if (!d.albums.length) box.textContent = 'În niciun album.';
}
async function applyDetail(it) { try { const d = await api('/api/photo/' + it.id); if (S.items[S.cur] === it) fillDetail(it, d); } catch (e) {} }
function fillDetail(it, d) {
  stackPanel(it); it.fav = d.fav; if (it._heart) it._heart.classList.toggle('on', d.fav); lbHeart(it); fillAlbums(it, d);
  $('#lbLoc').textContent = d.rel; $('#lbRes').textContent = `${d.w} × ${d.h}`; $('#lbSize').textContent = fmtSize(d.size);
  $('#lbFmt').textContent = d.fmt; $('#lbDim').textContent = (S.st ? S.st.dim : '') + ' dim.';
  // „Cameră și setări”: textele din EXIF sunt nesigure -> doar textContent, niciodată innerHTML
  const cam = $('#lbCam'), rows = d.exif || [];
  cam.replaceChildren(...rows.map(([k, v]) => { const r = el('div', '', k + ': '); r.appendChild(el('b', '', v)); return r; }));
  $('#lbCamBox').hidden = !rows.length;
  if (d.datetime) { $('#lbDate').textContent = d.datetime; $('#lbDate').title = (rows.find(r => r[0] === 'Data și ora') || [, ''])[1]; }
  $('#lbPlaceRow').hidden = true; $('#lbGpsRow').hidden = !d.gps;           // coordonatele vin din EXIF; harta se deschide doar când apeși linkul
  if (d.gps) {
    const loc = d.gps.loc; $('#lbPlaceRow').hidden = !loc;   // numele localității e informația principală; coordonatele sunt doar metadate
    if (loc) { const lbl = `${loc.city}, ${loc.country}`; $('#lbPlace').textContent = lbl; $('#lbPlace').title = `≈ ${loc.km} km de centrul localității · arată pozele de aici`; $('#lbPlace').onclick = () => setPlace({ type: 'city', key: loc.key, label: lbl }); }
    $('#lbGps').textContent = `${Math.abs(d.gps.lat).toFixed(5)}° ${d.gps.lat >= 0 ? 'N' : 'S'}, ${Math.abs(d.gps.lon).toFixed(5)}° ${d.gps.lon >= 0 ? 'E' : 'V'}`;
    $('#lbGpsLink').href = `https://www.openstreetmap.org/?mlat=${d.gps.lat}&mlon=${d.gps.lon}#map=15/${d.gps.lat}/${d.gps.lon}`;
    $('#lbNear').onclick = () => nearHere(d.gps);
  }
  const box = $('#lbTags'); box.replaceChildren(...d.tags.map(t => {
    const s = el('span', 'tagb' + ((d.auto || []).includes(t) ? ' auto' : ''), '#' + t), b = el('button', '', '×');
    s.title = (d.auto || []).includes(t) ? 'Etichetă automată (an / folder)' : 'Etichetă adăugată de tine'; b.title = 'Șterge eticheta';
    b.onclick = async () => applyTags(it, await api(`/api/photo/${it.id}/tags/${encodeURIComponent(t)}`, { method: 'DELETE' })); s.appendChild(b); return s; }));
  if (!d.tags.length) box.textContent = 'Nicio etichetă.';
}
function applyTags(it, d) { it.tags = d.tags.slice(0, 3); it.ntags = d.tags.length; fillTags(it); fillDetail(it, d); }
$('#btnAddTag').onclick = async () => {
  const it = S.items[S.cur], v = $('#newTag').value.trim(); if (!it || !v) return;
  try { applyTags(it, await api(`/api/photo/${it.id}/tags`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ tag: v }) })); $('#newTag').value = ''; }
  catch (e) { toast(e.message); }
};
$('#newTag').addEventListener('keydown', e => { if (e.key === 'Enter') $('#btnAddTag').click(); });
const delCfg = () => (S.st && S.st.settings) || { delete_mode: 'trash', trash_days: 30 };
function delConfirm(n, what) {
  const c = delCfg(), days = c.trash_days;
  return c.delete_mode === 'trash'
    ? `Mut ${what} în coș?\nFișierele se șterg definitiv după ${days > 0 ? days + ' zile' : 'ce golești tu coșul'}; până atunci le poți restaura (Panou › Coș).`
    : `Elimin ${what} din bibliotecă?\nFișierele de pe disc NU se șterg și nu vor fi reindexate.`;
}
const delAsk = (n, what) => ask({ body: delConfirm(n, what), ok: delCfg().delete_mode === 'trash' ? 'Mută în coș' : 'Elimină', danger: true });
function delResultToast(r) {
  if (r.mode !== 'trash') { toast(`${r.excluded} scoase din bibliotecă (fișierele rămân pe disc).`); return; }
  const parts = []; if (r.moved) parts.push(`${r.moved} mutate în coș`); if (r.missing) parts.push(`${r.missing} lipseau de pe disc`);
  if (r.failed && r.failed.length) parts.push(`${r.failed.length} NU s-au putut muta (${r.failed[0][1]})`);
  const msg = parts.join(' · ') || 'Nimic de făcut.';
  if (r.trash_ids && r.trash_ids.length) toastAction(msg, 'Anulează', () => undoDelete(r.trash_ids)); else toast(msg, 7000);
}
async function undoDelete(ids) {
  try { const r = await impPost('/api/trash/restore', { ids }); toast(`${r.restored} restaurate${r.scan_started ? '; se reindexează…' : ''}`, 5000); DUP.changed = true; refreshStatus(); }
  catch (e) { toast(e.message, 6000); }
}
function toastAction(msg, label, fn, ms = 10000) {
  const t = $('#toast'), b = el('button', 'btn sm', label); b.style.marginLeft = '10px'; toastHold = true;
  b.onclick = async () => { clearTimeout(toastT); t.classList.remove('show'); toastRelease(); await fn(); };
  t.replaceChildren(el('span', '', msg), b); t.classList.add('show'); clearTimeout(toastT); toastT = setTimeout(() => { t.classList.remove('show'); toastRelease(); }, ms);
}
$('#btnDel').onclick = async () => {
  const it = S.items[S.cur]; if (!it || (delCfg().delete_mode !== 'trash' && !await delAsk(1, `„${it.name}"`))) return;
  try { const r = await api('/api/photo/' + it.id, { method: 'DELETE' }); closeLb();
    if (r.failed && r.failed.length) refilter(); else {
      // Doar elimină dacă e randat
      if (it._el && it._rendered) it._el.remove();
      S.items = S.items.filter(i => i !== it);
      S.items.forEach((item, idx) => { item._virtualIndex = idx; });
      layoutRelayout();
    }
    refreshStatus(); loadColl(); delResultToast(r); }
  catch (e) { toast(e.message); }
};
const closeLb = () => { ssStop(); lbVideoStop(); $('#lb').classList.remove('isvideo'); if (Z.full) lbToggleFull(false); $('#lb').classList.remove('open'); Z.tok++; $('#lbImg').removeAttribute('src'); lbReloadIfStale(); };
// Reîncărcările de fundal (scanare/import terminat) nu schimbă lista cât timp o poză e deschisă: S.cur e un indice, iar favorit/etichetă/rotire/ștergere
// lucrează pe S.items[S.cur]. Lista se reîncarcă la închidere, într-un ciclu următor: cine a închis lightbox-ul ca să schimbe vizualizarea (căutare, hartă) apucă să o schimbe.
let lbStale = false;
function softReload() {
  if ($('#lb').classList.contains('open')) { lbStale = true; return; }
  // loadGallery(true) videază selecția: cine a bifat 40 de poze nu le pierde la sfârșitul unei scanări, ci primește butonul „reîncarcă”
  if (S.sel.size) { pill.textContent = 'Biblioteca s-a modificat — reîncarcă'; pill.classList.add('show'); return; }
  loadGallery(true);
}
function lbReloadIfStale() { if (lbStale) setTimeout(() => { lbStale = false; if (S.view === 'library' && S.mode === 'gallery' && !S.sim && !$('#lb').classList.contains('open')) softReload(); }, 0); }
$('#lbClose').onclick = closeLb;
$('#lbPrev').onclick = () => { ssStop(true); openLb(S.cur - 1); };
$('#lbNext').onclick = () => { ssStop(true); openLb(S.cur + 1); };
$('#lb').addEventListener('click', e => { if (e.target.id === 'lb') closeLb(); });
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && Z.full && $('#lb').classList.contains('open')) { lbToggleFull(false); return; }
  if (e.key === 'Escape') {
    // o singură fereastră pe apăsare: cea de sus (toate au același z-index, deci ultima din DOM)
    const top = [...document.querySelectorAll('.overlay.open')].pop();
    if (top) {
      const close = { prof: closeProf, dash: closeDash, imp: impClose, lb: closeLb, pprof: closeProfile, tree: closeTree, stk: stkClose, dup: dupClose, cmp: cmpClose, help: () => helpToggle(false) }[top.id];
      if (close) close(); else top.classList.remove('open');
      return;
    }
    if (!wideNav()) navToggle(false); hideSugg(); return;
  }
  if (e.ctrlKey || e.metaKey || e.altKey) return;   // Ctrl+R/F/S, Alt+← etc. sunt ale browserului: nu rotesc, nu comută, nu navighează
  if (e.key.length === 1 && e.key !== ' ' && !keysOn()) return;   // scurtăturile cu o literă/cifră pot fi dezactivate; săgețile, Esc și Spațiu rămân
  if (CMP.active && !$('#lb').classList.contains('open') && !/INPUT|SELECT|TEXTAREA/.test(document.activeElement.tagName)) {
    if (e.key === 'q' || e.key === 'Q') cmpNavLeft('L');
    else if (e.key === 'e' || e.key === 'E') cmpNavRight('L');
    else if (e.key === 'a' || e.key === 'A') cmpNavLeft('R');
    else if (e.key === 'd' || e.key === 'D') cmpNavRight('R');
    else if (e.key === 's' || e.key === 'S') cmpToggleSync();
    else if (e.key === 'x' || e.key === 'X') cmpSwap();
    else if (e.key === 'i' || e.key === 'I') cmpToggleInfo();
    return;
  }
  if (!$('#lb').classList.contains('open') || /INPUT|SELECT|TEXTAREA/.test(document.activeElement.tagName)) return;
  lbWake();
  const onBtn = /^(BUTTON|A)$/.test(document.activeElement.tagName);   // Space pe un buton focalizat îl apasă, nu pornește prezentarea
  const curIt = S.items[S.cur], isVid = !!curIt && curIt.kind === 'video';
  if (isVid && ((e.key === ' ' && !onBtn) || e.key === 'k' || e.key === 'K')) { e.preventDefault(); lbVideoToggle(); return; }       // Spațiu = play/pauză la clipuri
  if (isVid && (e.key === 'f' || e.key === 'F')) { const v = $('#lbVideo'); if (v.requestFullscreen) v.requestFullscreen().catch(() => {}); return; }
  if (isVid && !['ArrowLeft', 'ArrowRight', 'i', 'I'].includes(e.key)) return;                                         // zoom / rotire / comparare nu se aplică la video
  if (PAN_KEYS[e.key] && !isVid && lbZoomed()) { e.preventDefault(); lbPanBy(...PAN_KEYS[e.key]); }   // mărită: săgețile mută imaginea; poza următoare = butoanele sau 0
  else if (e.key === 'ArrowLeft') { ssStop(true); openLb(S.cur - 1); }
  else if (e.key === 'ArrowRight') { ssStop(true); openLb(S.cur + 1); }
  else if (e.key === '+' || e.key === '=') { ssStop(true); lbZoomBy(1.25); }
  else if (e.key === '-' || e.key === '_') { ssStop(true); lbZoomBy(1 / 1.25); }
  else if (e.key === '0') lbFit(); else if (e.key === '1') lbZoomTo(1);
  else if (e.key === 'f' || e.key === 'F') lbToggleFull(); else if (e.key === 'i' || e.key === 'I') lbToggleInfo();
  else if (e.key === 'r' || e.key === 'R') rotRotate(!e.shiftKey);   // Shift+R = stânga (cu Shift, `key` e „R”; Caps Lock nu schimbă sensul)
  else if (e.key === ' ' && !onBtn) { e.preventDefault(); ssToggle(); }
  else if (e.key === 'c' || e.key === 'C') { const n = S.items[S.cur + 1]; if (n) cmpOpen(S.items[S.cur], n); }
});

// ---------- vizualizare imagine: zoom, panoramare, „full view" ----------
const Z = { last: 0, s: 1, x: 0, y: 0, fit: 1, max: 8, nw: 0, nh: 0, bw: 0, bh: 0, ready: false, pts: new Map(), pinch: 0, drag: null, tok: 0, full: false, info: true, hideT: null, rotation: 0, slideshow: { active: false, interval: 3000, timerId: null, pausedByUser: false } };
const lbUrls = it => S.view === 'trash' ? [`/api/trash/${it.id}/image`, `/api/trash/${it.id}/thumb`] : [`/api/image/${it.id}`, `/api/thumb/${it.id}`];
const zClamp = (v, a, b) => Math.min(b, Math.max(a, v));
const vidUrl = it => S.view === 'trash' ? `/api/trash/${it.id}/video` : `/api/video/${it.id}`;
function lbVideoStop() {
  const v = $('#lbVideo'); try { v.pause(); } catch (e) {}
  v.removeAttribute('src'); v.removeAttribute('poster'); v.load(); $('#lbVid').hidden = true; $('#lbVidMsg').hidden = true;
}
function lbVideoToggle() { const v = $('#lbVideo'); if (v.paused) v.play().catch(() => {}); else v.pause(); }
function lbVideoMsg(text) {
  const it = S.items[S.cur], box = $('#lbVidMsg'); box.replaceChildren(el('div', '', text));        // doar textContent: numele vin din fișiere
  if (it && S.view !== 'trash') { const a = el('a', '', 'Descarcă fișierul'); a.href = `/api/video/${it.id}?dl=1`; box.append(a, document.createTextNode(' și deschide-l cu playerul sistemului.')); }
  box.hidden = false; $('#lbPlay').hidden = true;
}
(function () {                        // handler-ele playerului se leagă o singură dată
  const v = $('#lbVideo'), wrap = $('#lbVid');
  ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'wheel', 'dblclick', 'click', 'touchstart'].forEach(ev => wrap.addEventListener(ev, e => e.stopPropagation()));   // fără zoom / panoramare peste player
  v.addEventListener('play', () => { $('#lbPlay').hidden = true; ssStop(true); });
  v.addEventListener('pause', () => { if (!$('#lbVidMsg').hidden) return; $('#lbPlay').hidden = false; });
  v.addEventListener('ended', () => { $('#lbPlay').hidden = false; });
  v.addEventListener('error', () => { if (v.getAttribute('src')) lbVideoMsg('Browserul tău nu poate reda acest format sau acest codec video (fără conversie în aplicație).'); });
  v.addEventListener('loadeddata', () => { if (v.getAttribute('src') && v.videoWidth === 0) lbVideoMsg('Se aude sunetul, dar browserul nu poate afișa imaginea acestui videoclip (codec video nesuportat).'); });
  $('#lbPlay').onclick = lbVideoToggle;
})();
function lbShowVideo(it) {
  const v = $('#lbVideo'); ++Z.tok; $('#lbFaces').replaceChildren();
  $('#lb').classList.add('isvideo'); const img = $('#lbImg'); img.removeAttribute('src'); img.style.opacity = 0;
  $('#lbThumb').hidden = true; $('#lbLoading').hidden = true; $('#lbVidMsg').hidden = true; $('#lbPlay').hidden = false; $('#lbVid').hidden = false;
  Z.rotation = 0; rotUpdateUI();
  v.poster = S.view === 'trash' ? `/api/trash/${it.id}/thumb` : `/api/thumb/${it.id}`; v.src = vidUrl(it); v.load(); lbWake();
}
// Poze preîncălzite (url → Image, decodate în fundal): trecerea la vecini nu mai așteaptă rețeaua sau decodarea.
const LBC = new Map();
function lbWarm(n) {
  if (!n || n.kind === 'video') return;
  const u = lbUrls(n)[0], old = LBC.get(u); LBC.delete(u);
  const i = old || new Image(); if (!old) { i.src = u; i.decode().catch(() => {}); }
  LBC.set(u, i); if (LBC.size > 7) LBC.delete(LBC.keys().next().value);
}
function lbAhead() {                         // 2 poze în direcția de mers, 1 în spate
  const d = S.cur >= Z.last ? 1 : -1; Z.last = S.cur;
  [d, 2 * d, -d].forEach(k => lbWarm(S.items[S.cur + k]));
}
// Chenare la trecerea cursorului peste fețe (doar admin/editor; vizitatorii nu au persoane). Pozițiile sunt fracții din imagine,
// iar stratul #lbFaces are dimensiunea și transformarea imaginii, deci chenarele urmăresc zoom-ul, panoramarea și rotirea.
async function lbFacesLoad(it, tok) {
  if (S.view === 'trash' || !PPL.faces || isViewer()) return;      // chenarele fețelor din poză: doar administrator și editor
  try {
    if (!it._faces) it._faces = (await api('/api/photo/' + it.id + '/faces')).faces;
    if (tok !== Z.tok) return;
    const known = new Set(PPL.list.map(p => p.id)), box = $('#lbFaces');
    // toate fețele găsite; cele ale persoanelor neafișate în listă sunt „Necunoscut” și pot fi atribuite („Cine e?”)
    box.replaceChildren(...it._faces.map(f => {
      const d = el('div', 'fbox'); d.style.cssText = `left:${f.x * 100}%;top:${f.y * 100}%;width:${f.w * 100}%;height:${f.h * 100}%`;
      d.append(el('span', 'flbl', f.name || (known.has(f.person_id) ? tr('Persoană ' + f.person_id) : tr('Necunoscut'))));
      d.tabIndex = 0; d.setAttribute('role', 'button'); d.setAttribute('aria-label', d.textContent);   // accesibil de la tastatură: Enter / Space ca un clic
      d.addEventListener('click', e => { e.stopPropagation(); lbWho(it, f, d); });
      d.addEventListener('keydown', e => { if (e.target === d && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); e.stopPropagation(); d.click(); } });
      return d;
    }));
  } catch (e) {}
}
function lbShow(it) {
  if (it.kind === 'video') { lbAhead(); return lbShowVideo(it); }
  lbVideoStop(); $('#lb').classList.remove('isvideo');
  const [full, thumb] = lbUrls(it), tok = ++Z.tok, img = $('#lbImg'), ph = $('#lbThumb');
  const warm = LBC.get(full), hot = !!warm && warm.complete && warm.naturalWidth > 0;   // gata în memorie: fără miniatură și fără golire
  Z.ready = false; $('#lbImgBox').classList.remove('zoomed'); $('#lbFaces').replaceChildren(); lbFacesLoad(it, tok);
  if (!hot) { img.style.opacity = 0; img.removeAttribute('src'); ph.src = thumb; ph.hidden = false; $('#lbLoading').hidden = false; }
  img.onload = () => {
    if (tok !== Z.tok) return;
    Z.nw = img.naturalWidth; Z.nh = img.naturalHeight; img.style.width = Z.nw + 'px'; img.style.height = Z.nh + 'px'; $('#lbFaces').style.width = Z.nw + 'px'; $('#lbFaces').style.height = Z.nh + 'px';
    lbMeasure(); lbFit(); img.style.opacity = 1; ph.hidden = true; $('#lbLoading').hidden = true; Z.ready = true;
  };
  img.onerror = () => { if (tok === Z.tok) { ph.hidden = false; $('#lbLoading').hidden = false; $('#lbLoading').textContent = 'Nu pot afișa imaginea.'; } };
  $('#lbLoading').textContent = 'Se încarcă…'; img.src = full; lbAhead(); lbWake(); rotLoad(it);
}
async function rotLoad(it) {
  Z.rotation = 0; rotUpdateUI();
  if (!it.chash || it.kind === 'video') return;
  try { const r = await api('/api/photo/' + it.id + '/rotation'); Z.rotation = r.degrees || 0; rotUpdateUI(); }
  catch (e) { console.error('Failed to load rotation:', e); }
}
function rotUpdateUI() {
  const ind = $('#rotIndicator'), btn = $('#rotReset');
  ind.hidden = Z.rotation === 0; ind.textContent = Z.rotation + '°';
  btn.hidden = Z.rotation === 0; lbApply();
}
async function rotSet(degrees) {
  const it = S.items[S.cur]; if (!it || !it.chash) return;
  Z.rotation = degrees % 360;
  try { await impPost('/api/photo/' + it.id + '/rotation', { degrees: Z.rotation }); rotUpdateUI(); }
  catch (e) { toast('Nu s-a putut salva rotația: ' + e.message); }
}
function rotRotate(clockwise) {
  ssStop(true);
  const delta = clockwise ? 90 : -90;
  const newRot = (Z.rotation + delta + 360) % 360;
  Z.rotation = newRot;
  lbFit();  // Recalculate fit with new rotation
  rotSet(newRot);
}
async function rotReset() {
  const it = S.items[S.cur]; if (!it || !it.chash) return;
  try { await api('/api/photo/' + it.id + '/rotation', { method: 'DELETE' }); Z.rotation = 0; rotUpdateUI(); }
  catch (e) { toast('Nu s-a putut reseta rotația: ' + e.message); }
}
function rotGetDimensions() {
  return (Z.rotation === 90 || Z.rotation === 270) ? { w: Z.nh, h: Z.nw } : { w: Z.nw, h: Z.nh };
}
function ssStart() {
  if (S.items.length <= 1) return;
  Z.slideshow.active = true; Z.slideshow.pausedByUser = false;
  $('#ssPlay').classList.add('on'); $('#ssPlay').textContent = '⏸'; { const b = $('#ssPlay'); b.title = 'Oprește prezentarea (Spațiu)'; b.setAttribute('aria-label', b.title); } ssScheduleNext();
}
function ssStop(userPause = false) {
  Z.slideshow.active = false; if (userPause) Z.slideshow.pausedByUser = true;
  if (Z.slideshow.timerId) { clearTimeout(Z.slideshow.timerId); Z.slideshow.timerId = null; }
  $('#ssPlay').classList.remove('on'); $('#ssPlay').textContent = '▶'; { const b = $('#ssPlay'); b.title = 'Pornește prezentarea (Spațiu)'; b.setAttribute('aria-label', b.title); }
}
function ssToggle() {
  if (Z.slideshow.active) ssStop(true); else { ssStart(); lbWake(); }
}
function ssScheduleNext() {
  if (!Z.slideshow.active) return;
  Z.slideshow.timerId = setTimeout(() => {
    if (!Z.slideshow.active) return;
    let next = (S.cur + 1) % S.items.length, guard = S.items.length;
    while (S.items[next] && S.items[next].kind === 'video' && guard-- > 0) next = (next + 1) % S.items.length;      // prezentarea sare peste clipuri
    openLb(next);
  }, Z.slideshow.interval);
}
function ssSetInterval(ms) {
  Z.slideshow.interval = ms * 1000;
  if (Z.slideshow.active) { ssStop(); ssStart(); }
}
function lbMeasure() { const r = $('#lbImgBox').getBoundingClientRect(); Z.bw = r.width; Z.bh = r.height; }
function lbApply() {
  const img = $('#lbImg');
  img.style.transformOrigin = '0 0';

  // Calculate translation offset for rotation (applied after scale and rotate)
  let tx = Z.x, ty = Z.y;
  if (Z.rotation === 90) {
    tx = Z.x + Z.nh * Z.s;  // Shift right by scaled height
  } else if (Z.rotation === 180) {
    tx = Z.x + Z.nw * Z.s;  // Shift right by scaled width
    ty = Z.y + Z.nh * Z.s;  // Shift down by scaled height
  } else if (Z.rotation === 270) {
    ty = Z.y + Z.nw * Z.s;  // Shift down by scaled width
  }

  img.style.transform = `translate(${tx}px, ${ty}px) rotate(${Z.rotation}deg) scale(${Z.s})`;
  const fl = $('#lbFaces'); fl.style.transform = img.style.transform; fl.style.setProperty('--zs', Z.s);
  $('#zPct').textContent = Math.round(Z.s * 100) + '%'; $('#lbImgBox').classList.toggle('zoomed', Z.s > Z.fit * 1.02);
}
function lbClampPan() {
  const dim = rotGetDimensions();
  const w = dim.w * Z.s, h = dim.h * Z.s;
  Z.x = w <= Z.bw ? (Z.bw - w) / 2 : zClamp(Z.x, Z.bw - w, 0); Z.y = h <= Z.bh ? (Z.bh - h) / 2 : zClamp(Z.y, Z.bh - h, 0);
}
function lbFit() {
  if (!Z.nw) return; lbMeasure(); const pad = Z.full ? 0 : 12;
  const dim = rotGetDimensions();
  Z.fit = Math.min((Z.bw - 2 * pad) / dim.w, (Z.bh - 2 * pad) / dim.h, 3); Z.max = Math.max(Z.fit * 8, 4); Z.s = Z.fit; lbClampPan(); lbApply();
}
function lbRefit() { if (!Z.ready) return; const atFit = Z.s <= Z.fit * 1.001; if (atFit) lbFit(); else { lbMeasure(); lbClampPan(); lbApply(); } }
function lbZoomAt(cx, cy, s) {
  if (!Z.ready) return; s = zClamp(s, Z.fit, Z.max); Z.x = cx - (cx - Z.x) * (s / Z.s); Z.y = cy - (cy - Z.y) * (s / Z.s); Z.s = s; lbClampPan(); lbApply();
}
const lbZoomBy = f => lbZoomAt(Z.bw / 2, Z.bh / 2, Z.s * f);
const lbZoomTo = s => lbZoomAt(Z.bw / 2, Z.bh / 2, s);
const lbZoomed = () => Z.s > Z.fit * 1.02;
const PAN_KEYS = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
function lbPanBy(dx, dy) { if (!Z.ready) return; ssStop(true); Z.x -= dx * Z.bw * 0.2; Z.y -= dy * Z.bh * 0.2; lbClampPan(); lbApply(); lbWake(); }   // 2.5.7: alternativă la tragere
function lbWake() { const lb = $('#lb'); lb.classList.add('awake'); clearTimeout(Z.hideT); Z.hideT = setTimeout(() => lb.classList.remove('awake'), 2600); }
function lbSyncInfo() { $('#lb').classList.toggle('hasinfo', Z.info); $('#zInfo').classList.toggle('on', Z.info); setTimeout(lbRefit, 40); }
function lbToggleInfo() { Z.info = !Z.info; lbSyncInfo(); }
async function lbToggleFull(force) {
  const want = force !== undefined ? force : !Z.full; if (want === Z.full) return; Z.full = want; $('#lb').classList.toggle('full', want); Z.info = !want; lbSyncInfo();
  try { if (want && !document.fullscreenElement && $('#lb').requestFullscreen) await $('#lb').requestFullscreen(); else if (!want && document.fullscreenElement) await document.exitFullscreen(); } catch (e) {}
  setTimeout(lbRefit, 80); lbWake();
}
document.addEventListener('fullscreenchange', () => { if (!document.fullscreenElement && Z.full) { Z.full = false; $('#lb').classList.remove('full'); Z.info = true; lbSyncInfo(); } });
window.addEventListener('resize', () => { if ($('#lb').classList.contains('open')) lbRefit(); });
(() => {
  const box = $('#lbImgBox'), rel = e => { const r = box.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
  box.addEventListener('wheel', e => { e.preventDefault(); const [x, y] = rel(e); lbZoomAt(x, y, Z.s * Math.exp(-e.deltaY * (e.deltaMode === 1 ? 0.05 : 0.0016))); lbWake(); }, { passive: false });
  box.addEventListener('dblclick', e => { if (e.target.closest('.lbctl, .fbox, #lbWho')) return; const [x, y] = rel(e); lbZoomAt(x, y, Z.s > Z.fit * 1.05 ? Z.fit : Math.max(1, Z.fit * 2.5)); });
  box.addEventListener('pointerdown', e => {
    if (e.target.closest('.lbctl, .fbox, #lbWho')) return;   // cu captura pointerului, clicul pe chenar sau în panoul „Cine e?” ar ajunge la casetă
    try { box.setPointerCapture(e.pointerId); } catch (err) {}
    Z.pts.set(e.pointerId, [e.clientX, e.clientY]);
    if (Z.pts.size === 1) { Z.drag = { x: e.clientX, y: e.clientY, ox: Z.x, oy: Z.y }; } else if (Z.pts.size === 2) { const [a, b] = [...Z.pts.values()]; Z.pinch = Math.hypot(a[0] - b[0], a[1] - b[1]); Z.drag = null; }
  });
  box.addEventListener('pointermove', e => {
    lbWake(); if (!Z.pts.has(e.pointerId)) return; Z.pts.set(e.pointerId, [e.clientX, e.clientY]);
    if (Z.pts.size === 2 && Z.pinch) { const [a, b] = [...Z.pts.values()], d = Math.hypot(a[0] - b[0], a[1] - b[1]), r = box.getBoundingClientRect();
      lbZoomAt((a[0] + b[0]) / 2 - r.left, (a[1] + b[1]) / 2 - r.top, Z.s * (d / Z.pinch)); Z.pinch = d; ssStop(true); }
    else if (Z.drag && Z.s > Z.fit * 1.001) { Z.x = Z.drag.ox + e.clientX - Z.drag.x; Z.y = Z.drag.oy + e.clientY - Z.drag.y; lbClampPan(); lbApply(); box.classList.add('dragging'); ssStop(true); }
  });
  // C4: swipe orizontal = poza următoare/precedentă, în jos = închide. Doar cu un deget și la fit; butoanele rămân alternativa (2.5.7).
  let sw = null;
  box.addEventListener('pointerdown', e => { sw = e.pointerType !== 'mouse' && Z.pts.size === 1 && Z.s <= Z.fit * 1.001 && !e.target.closest('.lbctl, .fbox, #lbWho') ? { x: e.clientX, y: e.clientY, t: Date.now() } : null; });
  box.addEventListener('pointerup', e => {
    const g = sw; sw = null; if (!g || Z.pts.size !== 1 || Z.s > Z.fit * 1.001 || Date.now() - g.t > 800) return;
    const dx = e.clientX - g.x, dy = e.clientY - g.y;
    if (Math.abs(dx) > 60 && Math.abs(dx) > 1.5 * Math.abs(dy)) { ssStop(true); openLb(S.cur + (dx < 0 ? 1 : -1)); }
    else if (dy > 90 && dy > 1.5 * Math.abs(dx)) closeLb();
  });
  const up = e => { Z.pts.delete(e.pointerId); Z.pinch = 0; Z.drag = null; box.classList.remove('dragging'); };
  box.addEventListener('pointerup', up); box.addEventListener('pointercancel', up);
  box.addEventListener('wheel', e => { ssStop(true); }, { passive: true });
  $('#zIn').onclick = () => lbZoomBy(1.25); $('#zOut').onclick = () => lbZoomBy(1 / 1.25); $('#zFit').onclick = lbFit; $('#z11').onclick = () => lbZoomTo(1);
  document.querySelectorAll('#zPan button').forEach(b => b.onclick = () => lbPanBy(...b.dataset.pan.split(',').map(Number))); $('#zFull').onclick = () => lbToggleFull(); $('#zInfo').onclick = lbToggleInfo; $('#lb').addEventListener('pointermove', lbWake);
  $('#rotCCW').onclick = () => rotRotate(false); $('#rotCW').onclick = () => rotRotate(true); $('#rotReset').onclick = rotReset;
  $('#ssPlay').onclick = ssToggle;
  $('#ssSettings').onclick = () => { const o = $('#ssOverlay'); o.classList.toggle('show'); lbWake(); };
  $('#ssSlider').oninput = e => { const v = parseFloat(e.target.value); $('#ssValue').textContent = v + 's'; ssSetInterval(v); };
})();

// ---------- comparare side-by-side ----------
const CMP = {
  active: false, left: null, right: null, syncZoom: true, showInfo: true, drag: null, side: null,
  group: null, leftIdx: 0, rightIdx: 1,
  zoomL: { s:1, x:0, y:0, fit:1, max:8, nw:0, nh:0, bw:0, bh:0, ready:false },
  zoomR: { s:1, x:0, y:0, fit:1, max:8, nw:0, nh:0, bw:0, bh:0, ready:false }
};
const cmpClamp = (v, a, b) => Math.min(b, Math.max(a, v));
function cmpOpen(item1, item2, group = null) {
  ssStop(true); CMP.active = true; CMP.syncZoom = true;
  CMP.group = group || [item1, item2];
  CMP.leftIdx = 0; CMP.rightIdx = 1;
  CMP.left = CMP.group[0]; CMP.right = CMP.group[1];
  $('#cmp').classList.add('open'); $('#cmpSync').classList.add('on');
  cmpLoadImage('L', CMP.left); cmpLoadImage('R', CMP.right);
  cmpUpdateNav();
}
function cmpClose() {
  CMP.active = false; $('#cmp').classList.remove('open');
  $('#cmpImgL').removeAttribute('src'); $('#cmpImgR').removeAttribute('src');
}
function cmpLoadImage(side, item) {
  const z = side === 'L' ? CMP.zoomL : CMP.zoomR;
  const img = $('#cmpImg' + side), thumb = $('#cmpThumb' + side), load = $('#cmpLoad' + side);
  z.ready = false; img.style.opacity = 0; img.removeAttribute('src');
  thumb.src = `/api/thumb/${item.id}`; thumb.hidden = false; load.hidden = false;

  // Populate metadata
  const meta = $('#cmpMeta' + side);
  const nm = el('div'); nm.append(el('b', '', item.name));
  meta.replaceChildren(nm,
    el('div', '', `${item.w || '?'} × ${item.h || '?'} · ${item.size ? fmtSize(item.size) : '?'}`),
    el('div', '', `${item.date || '?'}${item.rel ? ' · ' + item.rel : ''}`));

  img.onload = () => {
    z.nw = img.naturalWidth; z.nh = img.naturalHeight;
    img.style.width = z.nw + 'px'; img.style.height = z.nh + 'px';
    cmpMeasure(side); cmpFit(side); img.style.opacity = 1; thumb.hidden = true; load.hidden = true; z.ready = true;
  };
  img.onerror = () => { load.textContent = 'Eroare'; };
  img.src = `/api/image/${item.id}`;
}
function cmpMeasure(side) {
  const z = side === 'L' ? CMP.zoomL : CMP.zoomR;
  const r = $('#cmpBox' + side).getBoundingClientRect(); z.bw = r.width; z.bh = r.height;
}
function cmpFit(side) {
  const z = side === 'L' ? CMP.zoomL : CMP.zoomR;
  if (!z.nw) return; cmpMeasure(side);
  z.fit = Math.min(z.bw / z.nw, z.bh / z.nh, 3); z.max = Math.max(z.fit * 8, 4);
  z.s = z.fit; cmpClampPan(side); cmpApply(side);
}
function cmpApply(side) {
  const z = side === 'L' ? CMP.zoomL : CMP.zoomR;
  const img = $('#cmpImg' + side);
  img.style.transform = `translate(${z.x}px, ${z.y}px) scale(${z.s})`;
  if (side === 'L') $('#cmpZoom').textContent = Math.round(z.s * 100) + '%';
}
function cmpClampPan(side) {
  const z = side === 'L' ? CMP.zoomL : CMP.zoomR;
  const w = z.nw * z.s, h = z.nh * z.s;
  z.x = w <= z.bw ? (z.bw - w) / 2 : cmpClamp(z.x, z.bw - w, 0);
  z.y = h <= z.bh ? (z.bh - h) / 2 : cmpClamp(z.y, z.bh - h, 0);
}
function cmpZoomAt(side, cx, cy, s) {
  const z = side === 'L' ? CMP.zoomL : CMP.zoomR;
  if (!z.ready) return; s = cmpClamp(s, z.fit, z.max);
  z.x = cx - (cx - z.x) * (s / z.s); z.y = cy - (cy - z.y) * (s / z.s); z.s = s;
  cmpClampPan(side); cmpApply(side);
  if (CMP.syncZoom) {
    const other = side === 'L' ? 'R' : 'L', oz = other === 'L' ? CMP.zoomL : CMP.zoomR;
    if (oz.ready) { const scale = s / z.fit * oz.fit; oz.s = cmpClamp(scale, oz.fit, oz.max); cmpClampPan(other); cmpApply(other); }
  }
}
function cmpToggleSync() {
  CMP.syncZoom = !CMP.syncZoom; $('#cmpSync').classList.toggle('on', CMP.syncZoom);
  if (CMP.syncZoom) { const scale = CMP.zoomL.s / CMP.zoomL.fit * CMP.zoomR.fit; CMP.zoomR.s = cmpClamp(scale, CMP.zoomR.fit, CMP.zoomR.max); cmpClampPan('R'); cmpApply('R'); }
}
function cmpToggleInfo() {
  CMP.showInfo = !CMP.showInfo; $('#cmpInfo').classList.toggle('on', CMP.showInfo);
  $('#cmpMetaL').style.display = CMP.showInfo ? 'block' : 'none';
  $('#cmpMetaR').style.display = CMP.showInfo ? 'block' : 'none';
}
function cmpSwap() {
  [CMP.left, CMP.right] = [CMP.right, CMP.left];
  [CMP.leftIdx, CMP.rightIdx] = [CMP.rightIdx, CMP.leftIdx];
  [CMP.zoomL, CMP.zoomR] = [CMP.zoomR, CMP.zoomL];
  cmpLoadImage('L', CMP.left); cmpLoadImage('R', CMP.right);
  cmpUpdateNav();
}
function cmpNavLeft(side) {
  if (!CMP.group || CMP.group.length < 2) return;
  if (side === 'L') {
    CMP.leftIdx = (CMP.leftIdx - 1 + CMP.group.length) % CMP.group.length;
    CMP.left = CMP.group[CMP.leftIdx];
    cmpLoadImage('L', CMP.left);
  } else {
    CMP.rightIdx = (CMP.rightIdx - 1 + CMP.group.length) % CMP.group.length;
    CMP.right = CMP.group[CMP.rightIdx];
    cmpLoadImage('R', CMP.right);
  }
  cmpUpdateNav();
}
function cmpNavRight(side) {
  if (!CMP.group || CMP.group.length < 2) return;
  if (side === 'L') {
    CMP.leftIdx = (CMP.leftIdx + 1) % CMP.group.length;
    CMP.left = CMP.group[CMP.leftIdx];
    cmpLoadImage('L', CMP.left);
  } else {
    CMP.rightIdx = (CMP.rightIdx + 1) % CMP.group.length;
    CMP.right = CMP.group[CMP.rightIdx];
    cmpLoadImage('R', CMP.right);
  }
  cmpUpdateNav();
}
function cmpUpdateNav() {
  if (CMP.group && CMP.group.length > 2) {
    $('#cmpNavL').hidden = false; $('#cmpNavR').hidden = false;
    $('#cmpLabelL').textContent = `Stânga (${CMP.leftIdx + 1}/${CMP.group.length})`;
    $('#cmpLabelR').textContent = `Dreapta (${CMP.rightIdx + 1}/${CMP.group.length})`;
  } else {
    $('#cmpNavL').hidden = true; $('#cmpNavR').hidden = true;
    $('#cmpLabelL').textContent = 'Stânga';
    $('#cmpLabelR').textContent = 'Dreapta';
  }
}
$('#cmpClose').onclick = cmpClose; $('#cmp').addEventListener('click', e => { if (e.target.id === 'cmp') cmpClose(); });
$('#cmpSwap').onclick = cmpSwap; $('#cmpSync').onclick = cmpToggleSync; $('#cmpInfo').onclick = cmpToggleInfo;
// Navigation buttons - use addEventListener for better reliability
document.getElementById('cmpNavLL').addEventListener('click', (e) => { e.stopPropagation(); cmpNavLeft('L'); });
document.getElementById('cmpNavLR').addEventListener('click', (e) => { e.stopPropagation(); cmpNavRight('L'); });
document.getElementById('cmpNavRL').addEventListener('click', (e) => { e.stopPropagation(); cmpNavLeft('R'); });
document.getElementById('cmpNavRR').addEventListener('click', (e) => { e.stopPropagation(); cmpNavRight('R'); });
window.addEventListener('resize', () => { if (CMP.active) { cmpFit('L'); cmpFit('R'); } });
['L', 'R'].forEach(side => {
  const box = $('#cmpBox' + side), rel = e => { const r = box.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
  box.addEventListener('wheel', e => { e.preventDefault(); const [x, y] = rel(e); cmpZoomAt(side, x, y, (side === 'L' ? CMP.zoomL.s : CMP.zoomR.s) * Math.exp(-e.deltaY * (e.deltaMode === 1 ? 0.05 : 0.0016))); }, { passive: false });
  box.addEventListener('dblclick', e => { const z = side === 'L' ? CMP.zoomL : CMP.zoomR, [x, y] = rel(e); cmpZoomAt(side, x, y, z.s > z.fit * 1.05 ? z.fit : Math.max(1, z.fit * 2.5)); });
  box.addEventListener('pointerdown', e => {
    // Don't start drag if clicking on a button
    if (e.target.tagName === 'BUTTON' || e.target.closest('button')) return;
    try { box.setPointerCapture(e.pointerId); } catch (err) {}
    CMP.drag = { x: e.clientX, y: e.clientY, ox: (side === 'L' ? CMP.zoomL : CMP.zoomR).x, oy: (side === 'L' ? CMP.zoomL : CMP.zoomR).y };
    CMP.side = side;
  });
  box.addEventListener('pointermove', e => {
    if (!CMP.drag || CMP.side !== side) return;
    const z = side === 'L' ? CMP.zoomL : CMP.zoomR;
    if (z.s > z.fit * 1.001) { z.x = CMP.drag.ox + e.clientX - CMP.drag.x; z.y = CMP.drag.oy + e.clientY - CMP.drag.y; cmpClampPan(side); cmpApply(side); box.classList.add('dragging'); }
  });
  const up = e => { CMP.drag = null; CMP.side = null; box.classList.remove('dragging'); };
  box.addEventListener('pointerup', up); box.addEventListener('pointercancel', up);
});


// „Cine e?”: atribuie fața unei persoane existente, uneia noi sau o separă într-o persoană nouă (grup greșit).
function lbWho(it, f, anchor) {
  const old = $('#lbWho'); if (old) old.remove();
  const box = $('#lbImgBox'), a = anchor.getBoundingClientRect(), b = box.getBoundingClientRect();
  const p = el('div'); p.id = 'lbWho';
  p.style.left = Math.max(4, Math.min(a.left - b.left, b.width - 300)) + 'px'; p.style.top = Math.max(4, Math.min(a.bottom - b.top + 6, b.height - 110)) + 'px';
  const known = PPL.list.find(o => o.id === f.person_id);
  // persoană cunoscută: fișa și arborele ei; „Schimbă persoana” deschide alegerea (corectarea unei greșeli)
  if (known && !anchor.dataset.change) {
    const go = (fn) => () => { p.remove(); fn(known.id); };
    const fisa = el('button', 'btn sm', 'Fișa'), arb = el('button', 'btn sm', 'Arbore'), sch = el('button', 'btn sm', 'Schimbă persoana'), x = el('button', 'btn sm', 'Renunță');
    fisa.onclick = go(openProfile); arb.onclick = go(openTree); x.onclick = () => p.remove();
    sch.onclick = () => { p.remove(); anchor.dataset.change = '1'; lbWho(it, f, anchor); delete anchor.dataset.change; };
    const nm = el('b', '', personName(known)); nm.style.cssText = 'align-self:center;padding:0 4px';
    p.append(nm, fisa, arb, sch, x); box.append(p); fisa.focus(); return;
  }
  const json = body => ({ method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  const done = async () => { p.remove(); await loadPeople(); delete it._faces; lbFacesLoad(it, Z.tok); };
  const run = fn => async () => { try { await fn(); } catch (e) { toast(e.message, 6000); } };
  // 1) o persoană existentă (sau separarea într-una nouă, fără nume)
  const sel = el('select', 'field'); sel.setAttribute('aria-label', 'Cine e?');
  sel.append(new Option('Cine e?', ''), ...PPL.list.slice().sort((x, y) => personName(x).localeCompare(personName(y), LOCALE)).map(o => new Option(personName(o), o.id)), new Option('⇄ Separă într-o persoană nouă', 'split'));
  sel.onchange = run(async () => {
    if (!sel.value) return;
    await api('/api/faces/' + f.id + '/assign', json(sel.value === 'split' ? {} : { person: +sel.value })); await done();
  });
  // 2) o persoană care nu există încă: se creează cu numele scris aici. Dacă fața face parte dintr-un grup fără nume (cu alte fețe
  //    asemănătoare), grupul primește numele, ca și celelalte poze ale persoanei să fie recunoscute; altfel se creează persoana și i se atribuie fața.
  const name = el('input', 'field'); name.placeholder = 'Nume nou (prenume nume)'; name.maxLength = 60; name.setAttribute('aria-label', 'Numele persoanei noi');
  const create = el('button', 'btn pri sm', 'Creează persoana');
  create.onclick = run(async () => {
    const n = name.value.trim(); if (!n) { name.focus(); return; }
    if (f.person_id != null && !known) await api('/api/people/' + f.person_id, { method: 'PATCH', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name: n }) });
    else { const r = await api('/api/people', json({ name: n })); await api('/api/faces/' + f.id + '/assign', json({ person: r.id })); }
    await done();
  });
  name.addEventListener('keydown', e => { if (e.key === 'Enter') create.click(); });
  const cancel = el('button', 'btn sm', 'Renunță'); cancel.onclick = () => p.remove();
  const r1 = el('div', 'row'), r2 = el('div', 'row'); r1.style.gap = r2.style.gap = '6px'; r2.style.flexWrap = 'nowrap';
  r1.append(sel, cancel); r2.append(name, create); name.style.flex = '1'; name.style.minWidth = '0';
  p.append(r1, r2); box.append(p); name.focus();
}
