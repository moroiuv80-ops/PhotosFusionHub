// Decupajul feței, sau o siluetă la persoanele fără nicio față (create manual, de ex. strămoși).
function avatar(p, cls) {
  if (p.face != null) { const im = el('img', cls); im.src = '/api/face/' + p.face; im.alt = ''; im.loading = 'lazy'; return fadeIn(im); }
  const s = el('span', cls + ' sil'); s.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="8.5" r="4"/><path d="M4 21c0-4.4 3.6-7 8-7s8 2.6 8 7z"/></svg>'; return s;
}
// ---------- persoane (recunoaștere facială) ----------
// Date biometrice: serverul le dă doar administratorului și editorilor (403 la vizitatori -> butonul din navigare rămâne ascuns).
const PPL = { list: [], enabled: false, models: false, pending: 0, faces: 0, allowed: false };   // allowed = contul are voie la persoane (admin/editor), chiar dacă lista e încă goală
const personName = p => p.name || tr('Persoană ' + p.id);

// Vizitatorul (viewer) vede persoanele și arborele doar pentru citire; administratorul și editorul le și modifică.
const isViewer = () => !!(ME && ME.role === 'viewer');
let pplRetry = 0, pplTimer = 0;
async function loadPeople() {
  clearTimeout(pplTimer);
  try { const r = await api('/api/people'); Object.assign(PPL, { list: r.people, enabled: r.enabled, models: r.models, pending: r.pending, faces: r.faces, allowed: true }); pplRetry = 0; }
  catch (e) {
    // doar un refuz real (403) ascunde „Persoane”; o eroare trecătoare (server ocupat la pornire, în timpul indexării) păstrează starea și reîncearcă
    if (e.status === 403) Object.assign(PPL, { list: [], enabled: false, faces: 0, allowed: false });
    else if (pplRetry < 3) pplTimer = setTimeout(loadPeople, [3000, 8000, 20000][pplRetry++]);
  }
  if (S.person && !PPL.list.some(p => p.id === S.person.id)) S.person = null;
  S.items.forEach(i => { delete i._faces; });             // numele din chenarele pozei se reiau la următoarea deschidere (persoana a fost unită sau ștearsă)
  renderPeople(); renderFacesSettings();
}
// butonul „Persoane” din navigare (cu contor) și, dacă e deschis, panoul
function renderPeople() { renderLib(true); if (S.view === 'people') refreshPeoplePanel(); }

// galeria filtrată pe o persoană (și, opțional, pe un loc), de oriunde: din panou, din fișă sau din locațiile ei
async function showPerson(p, place) {
  if (!await famLeave()) return;                                 // modificări nesalvate în fișă: întreabă înainte să le pierzi
  closeProfile(); S.person = { id: p.id, name: personName(p) }; if (place) { S.place = place; S.geo = null; }
  window.scrollTo({ top: 0 }); renderActive(); renderLib(true); refilter(); navAfterPick();
}

// ---------- panoul „Persoane” (vizualizare în zona principală, ca Evenimente / Spațiu) ----------
const PP = { q: '', sort: 'name', filter: 'all', grid: null, info: null };
const plain = s => (s || '').normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();

async function enterPeople() {
  if (S.view === 'people') return; layoutOff(); clearSel(); closeLb(); hidePill(); showEmpty(''); setView('people');
  S.items = []; grid.replaceChildren(); window.scrollTo({ top: 0 }); renderLib(true);
  const box = $('#peopleView'); box.replaceChildren(loadingNode('Se încarcă…'));
  try { await famLoad(); } catch (e) { box.replaceChildren(el('div', 'sub', e.message)); return; }
  if (S.view === 'people') buildPeoplePanel();
}
async function refreshPeoplePanel() { try { await famLoad(); } catch (e) { return; } if (S.view === 'people' && PP.grid) paintPeopleGrid(); }

function buildPeoplePanel() {
  const box = $('#peopleView'), head = el('div', 'row'), bar = el('div', 'row pp-bar'), admin = !!(ME && ME.role === 'admin'), view = isViewer();
  const btn = (label, fn, cls) => { const b = el('button', 'btn sm' + (cls ? ' ' + cls : ''), label); b.onclick = fn; return b; };
  const ged = el('a', 'btn sm', 'Export GEDCOM'); ged.href = '/api/people/gedcom'; ged.download = 'arbore.ged';
  const file = el('input'); file.type = 'file'; file.accept = '.ged,.gedcom,text/plain'; file.hidden = true; file.onchange = e => { const f = e.target.files[0]; e.target.value = ''; if (f) famImportGedcom(f); };
  head.append(el('h2', '', 'Persoane'), el('span', 'sub', ''), el('span', 'grow'), ...(view ? [] : [btn('＋ Persoană nouă', famNewPerson, 'pri')]), btn('Arbore genealogic', () => openTree(null)), ...(view ? [] : [ged]), ...(admin ? [btn('Import GEDCOM', () => file.click()), file] : []));
  PP.info = head.children[1];
  const q = el('input', 'field'); q.type = 'search'; q.placeholder = 'Caută o persoană…'; q.setAttribute('aria-label', 'Caută o persoană'); q.value = PP.q; q.oninput = () => { PP.q = q.value; paintPeopleGrid(); };
  const sort = el('select', 'field'); sort.setAttribute('aria-label', 'Sortează persoanele');
  [['name', 'Nume (A–Z)'], ['photos', 'Număr de poze'], ['birth', 'An naștere']].forEach(([v, t]) => sort.append(new Option(t, v))); sort.value = PP.sort; sort.onchange = () => { PP.sort = sort.value; paintPeopleGrid(); };
  const chips = el('div', 'chips'); chips.style.margin = '0';
  [['all', 'Toate'], ['named', 'Cu nume'], ['unnamed', 'De identificat'], ['nophotos', 'Fără poze']].filter(([v]) => !(view && (v === 'unnamed' || v === 'named'))).forEach(([v, t]) => {
    const c = el('button', 'chip' + (PP.filter === v ? ' on' : ''), t); c.dataset.f = v; c.dataset.t = t; c.setAttribute('aria-pressed', String(PP.filter === v));
    c.onclick = () => { PP.filter = v; chips.querySelectorAll('.chip').forEach(x => { x.classList.toggle('on', x.dataset.f === v); x.setAttribute('aria-pressed', String(x.dataset.f === v)); }); paintPeopleGrid(); }; chips.append(c);
  });
  PP.chips = chips; bar.append(q, sort, chips);
  PP.grid = el('div', 'pp-grid'); box.replaceChildren(head, bar, el('div', 'sub pp-note', view ? 'Clic pe o persoană = fișa ei (date, rude, locații).' : 'Clic pe o persoană = fișa ei (date, rude, locații). Persoanele „de identificat” sunt grupuri de fețe fără nume: scrie un nume ca să le salvezi.'), PP.grid);
  paintPeopleGrid();
}

function paintPeopleGrid() {
  const all = (FAM.g ? FAM.g.people : []).filter(p => !isViewer() || p.name), nq = plain(PP.q.trim());
  const list = all.filter(p => (PP.filter === 'all' || (PP.filter === 'named' && p.name) || (PP.filter === 'unnamed' && !p.name) || (PP.filter === 'nophotos' && !p.photos))
    && (!nq || plain(p.name + ' ' + p.birth_name).includes(nq)));
  const byName = (a, b) => (!!b.name - !!a.name) || personName(a).localeCompare(personName(b), LOCALE);
  list.sort(PP.sort === 'photos' ? (a, b) => b.photos - a.photos || byName(a, b) : PP.sort === 'birth' ? (a, b) => (a.birth || '9').localeCompare(b.birth || '9') || byName(a, b) : byName);
  PP.info.textContent = `${list.length.toLocaleString(LOCALE)} / ${all.length.toLocaleString(LOCALE)}`;
  const cnt = { all: all.length, named: all.filter(p => p.name).length, unnamed: all.filter(p => !p.name).length, nophotos: all.filter(p => !p.photos).length };
  PP.chips.querySelectorAll('.chip').forEach(c => { c.textContent = tr(c.dataset.t) + ' '; c.append(el('span', 'pc-cnt', cnt[c.dataset.f].toLocaleString(LOCALE))); });
  if (!all.length) { PP.grid.replaceChildren(el('div', 'sub', isViewer() ? 'Nicio persoană încă.' : PPL.enabled ? 'Nicio persoană încă. Fețele se analizează la scanare.' : 'Nicio persoană încă. Pornește recunoașterea facială din Panou sau adaugă manual o persoană.')); return; }
  if (!list.length) { PP.grid.replaceChildren(el('div', 'sub', 'Nicio persoană nu se potrivește.')); return; }
  // câte 120 de carduri odată: mii de grupuri de fețe „de identificat” ar fi mii de noduri cu imagine și câmp de text
  const step = 120; let shown = 0; const more = el('button', 'btn'); more.style.cssText = 'grid-column:1/-1;justify-self:center';
  const next = () => {
    const part = list.slice(shown, shown + step); shown += part.length; more.remove(); PP.grid.append(...part.map(personCard));
    if (shown < list.length) { more.textContent = tr('Arată mai multe') + ` (${(list.length - shown).toLocaleString(LOCALE)})`; PP.grid.append(more); }
  };
  more.onclick = next; PP.grid.replaceChildren(); next();
}

function personCard(p) {
  const card = el('div', 'pcard2'), main = el('button', 'pc-main'); main.type = 'button'; main.title = 'Deschide fișa';
  const av = el('span', 'pc-av' + (p.name ? '' : ' un')); av.append(avatar(p, 'pbig'));
  main.append(av, el('span', 'pc-name' + (p.name ? '' : ' un'), p.name ? personName(p) : tr('De identificat')), el('span', 'sub pc-years', famYears(p)));
  card.append(el('span', 'pc-badge' + (p.photos ? '' : ' none'), p.photos ? p.photos.toLocaleString(LOCALE) : '0')); card.lastChild.title = tr(p.photos ? `${p.photos.toLocaleString(LOCALE)} poze` : 'fără poze');
  main.onclick = () => openProfile(p.id); card.append(main);
  if (!p.name && !isViewer()) {                          // etichetare rapidă direct pe card
    const row = el('div', 'pc-quick'), inp = el('input', 'field'), ok = el('button', 'btn sm pri'); ok.innerHTML = ic('check', 16); ok.title = tr('Salvează'); ok.setAttribute('aria-label', 'Salvează'); inp.placeholder = 'Dă un nume'; inp.maxLength = 60; inp.setAttribute('aria-label', 'Numele persoanei');
    const save = async () => { const n = inp.value.trim(); if (!n) { inp.focus(); return; } try { await apiJ('/api/people/' + p.id, 'PATCH', { name: n }); await loadPeople(); await famChanged(); } catch (e) { toast(e.message, 6000); } };
    ok.onclick = save; inp.addEventListener('keydown', e => { if (e.key === 'Enter') save(); }); row.append(inp, ok); card.append(row);
  }
  if (p.photos) { const ph = el('button', 'btn sm', 'Arată pozele'); ph.onclick = () => showPerson(p); card.append(ph); }
  return card;
}

// ---------- setări: pornire / oprire, scanare, ștergere ----------
function renderFacesSettings() {
  const box = $('#facesBox'); if (!box) return;
  $('#setFaces').checked = PPL.enabled; $('#setFaces').disabled = !PPL.models;
  $('#setFacesInfo').textContent = !PPL.models ? '(lipsesc modelele din models/faces — vezi MODEL.md)' : PPL.enabled ? `— ${PPL.faces.toLocaleString(LOCALE)} fețe găsite, ${PPL.pending.toLocaleString(LOCALE)} poze de analizat` : '';
  $('#facesScan').disabled = !PPL.enabled;
}
$('#setFaces').onchange = async () => {
  try { await impPost('/api/settings', { faces: $('#setFaces').checked }); await loadPeople(); if ($('#setFaces').checked) toast('Fețele se analizează la următoarea scanare (sau apasă „Scanează fețele”, care nu așteaptă indexarea pentru căutare).', 6000); }
  catch (e) { toast(e.message, 6000); loadPeople(); }
};
$('#facesScan').onclick = async () => { try { const r = await impPost('/api/scan', { job: 'faces' }); toast(r.started ? 'Analiza fețelor a pornit.' : 'O scanare rulează deja.'); refreshStatus(); } catch (e) { toast(e.message, 5000); } };
$('#facesClear').onclick = async () => {
  if (!await ask({ body: 'Ștergi datele faciale (fețe, vectori, decupaje)? Persoanele cu nume, fișele lor și arborele genealogic rămân. Pozele nu se modifică.', ok: 'Șterge', danger: true })) return;
  try { await impPost('/api/faces/clear', {}); S.person = null; toast('Datele faciale au fost șterse.'); await loadPeople(); renderActive(); refilter(); } catch (e) { toast(e.message, 6000); }
};
