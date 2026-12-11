// ---------- fișa persoanei: date, relații de rudenie, GEDCOM ----------
// Date private (persoane în viață): serverul le dă doar administratorului și editorilor. Graful (persoane + relații) se cere întreg
// la fiecare deschidere; frații și restul rudelor se deduc aici din relațiile părinte→copil și partener.
const FAM = { g: null, by: new Map(), id: null };
const apiJ = (url, method, body) => api(url, { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body || {}) });
const famYears = p => { const y = s => (s || '').slice(0, 4); return p.birth || p.death ? `${y(p.birth) || '?'}–${y(p.death)}` : ''; };
const byFamName = (a, b) => personName(a).localeCompare(personName(b), LOCALE);

async function famLoad() { FAM.g = await api('/api/people/graph'); FAM.by = new Map(FAM.g.people.map(p => [p.id, p])); return FAM.g; }

function famRels(id) {
  const g = FAM.g, get = i => FAM.by.get(i), ok = r => r.p;
  const parents = g.parents.filter(e => e.child === id).map(e => ({ p: get(e.parent), kind: e.kind })).filter(ok);
  const children = g.parents.filter(e => e.parent === id).map(e => ({ p: get(e.child), kind: e.kind })).filter(ok);
  const partners = g.partners.filter(x => x.a === id || x.b === id).map(x => ({ p: get(x.a === id ? x.b : x.a), kind: x.kind, start: x.start, end: x.end })).filter(ok);
  const mine = new Set(parents.map(r => r.p.id));
  const sibs = [...new Set(g.parents.filter(e => mine.has(e.parent) && e.child !== id).map(e => e.child))].map(get).filter(Boolean).map(p => ({ p }));
  return { parents, children, partners, sibs };
}

// Ce se schimbă după orice modificare: graful, lista de persoane (și panoul „Persoane”, prin `renderPeople`), fișa și arborele, dacă sunt deschise.
// Relațiile se schimbă fără a redesena formularul: ce ai scris în câmpuri și nu ai salvat încă rămâne pe loc.
async function famRelChanged() {
  await famLoad(); await loadPeople();
  if ($('#pprof').classList.contains('open') && FAM.relsBox && FAM.by.get(FAM.id)) fillRels(FAM.relsBox, FAM.by.get(FAM.id));
  if ($('#tree').classList.contains('open')) renderTree();
}
// Modificări nesalvate în fișă: întrebăm înainte să le pierdem (închidere, trecere la o rudă, arbore, galerie).
async function famLeave() { if (!FAM.dirty) return true; if (!await ask({ body: 'Ai modificări nesalvate în fișă. Renunți la ele?', ok: 'Renunță la modificări', cancel: 'Rămân în fișă', danger: true })) return false; FAM.dirty = false; return true; }
async function famChanged() {
  await famLoad(); await loadPeople();
  if ($('#pprof').classList.contains('open')) renderProfile();
  if ($('#tree').classList.contains('open')) renderTree();
}

function relNote(type, r) {
  if (type === 'partner') return (r.kind === 'married' ? tr('căsătoriți') : tr('parteneri')) + (r.start ? ' · ' + tr('din') + ' ' + r.start : '') + (r.end ? ' · ' + tr('până în') + ' ' + r.end : '');
  return r.kind === 'adoptive' ? tr('adoptiv') : '';
}

function relAdder(type, taken) {
  const row = el('div', 'row'); row.style.gap = '6px';
  const sel = el('select', 'field'); sel.setAttribute('aria-label', 'Adaugă relație');
  sel.append(new Option('Adaugă…', ''), ...FAM.g.people.filter(o => !taken.has(o.id)).sort(byFamName).map(o => new Option(personName(o) + (famYears(o) ? ' (' + famYears(o) + ')' : ''), o.id)), new Option('＋ Persoană nouă…', 'new'));
  const how = el('select', 'field'); how.setAttribute('aria-label', 'Tipul relației');
  how.append(...(type === 'partner' ? [['married', 'Căsătoriți'], ['partner', 'Parteneri']] : [['bio', 'Biologic'], ['adoptive', 'Adoptiv']]).map(([v, t]) => new Option(t, v)));
  const start = type === 'partner' ? datePick('', 'Din data') : null;
  sel.onchange = async () => {
    const v = sel.value; sel.value = ''; if (!v) return;
    try {
      let other = +v;
      if (v === 'new') { const n = await askText('Numele persoanei noi:'); if (!n) return; other = (await apiJ('/api/people', 'POST', { name: n })).id; }
      const r = await apiJ(`/api/people/${FAM.id}/relations`, 'POST', { type, other, how: how.value, start: start ? start.val() : '' });
      if (r.warnings.length) toast(r.warnings.join(' '), 7000);
      await famRelChanged();
    } catch (e) { toast(e.message, 6000); }
  };
  row.append(sel, how); if (start) row.append(start); return row;
}

function relSection(title, type, items, editable) {
  const box = el('div', 'rsec'), list = el('div', 'col'); list.style.gap = '4px';
  box.append(el('b', '', title), list);
  if (!items.length) list.append(el('span', 'sub', '—'));
  items.forEach(r => {
    const row = el('div', 'row'), go = el('button', 'chip', personName(r.p)); row.style.gap = '8px';
    go.onclick = async () => { if (!await famLeave()) return; FAM.id = r.p.id; renderProfile(); };
    row.append(avatar(r.p, 'pface'), go, el('span', 'sub', famYears(r.p)), el('span', 'sub', relNote(type, r)));
    if (editable) {
      const x = el('button', 'iconbtn', '×'); x.title = 'Scoate relația'; x.setAttribute('aria-label', 'Scoate relația');
      x.onclick = async () => { try { await apiJ(`/api/people/${FAM.id}/relations/remove`, 'POST', { type, other: r.p.id }); await famRelChanged(); } catch (e) { toast(e.message, 6000); } };
      row.append(x);
    }
    list.append(row);
  });
  if (editable) box.append(relAdder(type, new Set([FAM.id, ...items.map(r => r.p.id)])));
  return box;
}

// Dată parțială cu picker nativ: selector de precizie (An / Lună / Zi) + câmpul potrivit (număr, lună sau calendar), ca în filtrul de date
// din galerie. Valoarea e `AAAA`, `AAAA-LL` sau `AAAA-LL-ZZ` (`''` = necunoscută), exact ce acceptă serverul (`check_date`).
// shortcut: Firefox desktop nu are `type=month` (cade pe text, cu `pattern` AAAA-LL); de înlocuit cu două selectoare dacă devine o problemă.
const DATE_MODES = [['year', 'An', 4], ['month', 'Lună', 7], ['day', 'Zi', 10]];
function datePick(value, label) {
  const wrap = el('div', 'dpick'), prec = el('select', 'field'), inp = el('input', 'field'); wrap.setAttribute('role', 'group'); wrap.setAttribute('aria-label', label);
  prec.setAttribute('aria-label', 'Precizia datei: ' + label); prec.append(...DATE_MODES.map(([m, t]) => new Option(t, m)));
  inp.setAttribute('aria-label', label);
  let mode = value.length === 4 ? 'year' : value.length === 7 ? 'month' : 'day', min = '';
  const fit = (v, len) => v.length >= len ? v.slice(0, len) : !v ? '' : len === 7 ? v + '-01' : v.length === 4 ? v + '-01-01' : v + '-01';   // grosier→fin: prima lună/zi, vizibilă în câmp
  const paint = v => {
    prec.value = mode; inp.type = mode === 'year' ? 'number' : mode === 'month' ? 'month' : 'date';
    if (mode === 'year') { inp.min = min.slice(0, 4) || 1000; inp.max = 2999; inp.step = 1; inp.placeholder = 'AAAA'; inp.removeAttribute('pattern'); }
    else { inp.removeAttribute('max'); inp.removeAttribute('step'); inp.placeholder = mode === 'month' ? 'AAAA-LL' : ''; inp.setAttribute('pattern', mode === 'month' ? '\\d{4}-\\d{2}' : '\\d{4}-\\d{2}-\\d{2}');
      inp.min = fit(min, mode === 'month' ? 7 : 10) || ''; if (!inp.min) inp.removeAttribute('min'); }
    inp.value = v;
  };
  wrap.val = () => { const v = inp.value.trim(); return mode === 'year' ? (/^\d{4}$/.test(v) ? v : '') : v; };
  wrap.setMin = v => { min = v || ''; paint(wrap.val()); };
  prec.onchange = () => { const len = DATE_MODES.find(m => m[0] === prec.value)[2]; mode = prec.value; paint(fit(inp.value.trim().slice(0, 10), len)); };
  wrap.append(prec, inp); paint(value); return wrap;
}

const PROFILE_FIELDS = [['first_name', 'Prenume'], ['last_name', 'Nume de familie'], ['birth_name', 'Nume la naștere'], ['birth', 'Data nașterii'], ['death', 'Data decesului'], ['birth_place', 'Locul nașterii']];

function fillRels(rels, p) {
  const r = famRels(p.id); if (FAM.relsTab) FAM.relsTab.textContent = 'Rude (' + (r.parents.length + r.partners.length + r.children.length + r.sibs.length) + ')';
  rels.replaceChildren(relSection('Părinți', 'parent', r.parents, !isViewer()), relSection('Parteneri', 'partner', r.partners, !isViewer()), relSection('Copii', 'child', r.children, !isViewer()), relSection('Frați și surori (deduși)', 'sib', r.sibs, false));
}

// Fișa în 3 tab-uri (Date · Locații vizitate · Rude): antetul și bara de tab-uri rămân pe loc, doar panoul activ derulează, deci înălțimea modalului nu depinde de date.
// Panourile se ascund, nu se șterg: ce ai scris în formular rămâne la trecerea pe alt tab. Locațiile se cer la prima deschidere a tab-ului.
function famTab(k, focus) {
  if (!document.getElementById('ppt-' + k)) k = 'date'; FAM.tab = k;
  tabMark($('#ppTabs'), k, focus); document.querySelectorAll('#pprofBody .dp').forEach(x => { x.hidden = x.dataset.k !== k; });
  const box = FAM.placesBox; if (k === 'places' && box && !box.dataset.loaded) { box.dataset.loaded = '1'; famPlaces(FAM.by.get(FAM.id), box); }
}
function renderProfile() {
  const p = FAM.by.get(FAM.id), body = $('#pprofBody'); if (!p) { closeProfile(); return; }
  $('#pprofTitle').textContent = personName(p);
  const ro = isViewer(), head = el('div', 'row pp-head'), who = el('div', 'pp-who'), acts = el('div', 'row pp-acts');   // vizitatorul: fișa doar de citire
  who.append(el('b', '', personName(p)), el('div', 'sub', [famYears(p), p.photos ? `${p.photos.toLocaleString(LOCALE)} poze` : 'fără poze'].filter(Boolean).join(' · ')), acts);
  const av = avatar(p, 'pbig'); FAM.avatarEl = av; head.append(av, who);
  const tree = el('button', 'btn sm', 'Arbore'); tree.type = 'button'; tree.onclick = async () => { if (!await famLeave()) return; closeProfile(); openTree(p.id); }; acts.append(tree);
  if (p.photos) { const ph = el('button', 'btn sm', 'Arată pozele'); ph.type = 'button'; ph.onclick = async () => { if (await famLeave()) showPerson(p); }; acts.append(ph); }
  const pick = el('div', 'avpick'); pick.hidden = true;
  if (p.face != null && !ro) {                               // fotografia de profil se alege dintre fețele persoanei (selectorul stă în tab-ul Date)
    const chg = el('button', 'btn sm', 'Schimbă fotografia'); chg.type = 'button'; chg.setAttribute('aria-expanded', 'false');
    chg.onclick = () => { famTab('date'); pick.hidden = !pick.hidden; chg.setAttribute('aria-expanded', String(!pick.hidden)); if (!pick.hidden) famAvatarPicker(p, pick); };
    acts.append(chg);
  }

  const bar = el('div', 'tabs'), mk = (k, label) => { const t = el('button', 'tab', label); t.type = 'button'; t.id = 'ppt-' + k; t.dataset.k = k; t.setAttribute('role', 'tab'); t.setAttribute('aria-controls', 'ppp-' + k); t.setAttribute('aria-selected', 'false'); t.tabIndex = -1; return t; };
  bar.id = 'ppTabs'; bar.setAttribute('role', 'tablist'); bar.setAttribute('aria-label', 'Secțiunile fișei');
  const tDate = mk('date', 'Date'), tPlaces = p.photos ? mk('places', 'Locații vizitate') : null, tRels = mk('rels', 'Rude (0)'); FAM.relsTab = tRels;
  bar.append(tDate, ...(tPlaces ? [tPlaces] : []), tRels);
  const panel = (k, ...kids) => { const d = el('div', 'dp'); d.id = 'ppp-' + k; d.dataset.k = k; d.hidden = true; d.setAttribute('role', 'tabpanel'); d.setAttribute('aria-labelledby', 'ppt-' + k); d.tabIndex = 0; d.append(...kids); return d; };

  let dateKids;
  if (ro) {
    const grid = el('div', 'fgrid'), field = (label, txt) => { const d = el('div', 'flab'); d.append(el('span', 'sub', label), el('span', '', txt)); grid.append(d); return d; };
    PROFILE_FIELDS.forEach(([k, label]) => { if (p[k]) field(label, p[k]); });
    if (p.sex) field('Sex', p.sex === 'm' ? 'Bărbat' : 'Femeie');
    if (p.notes) { const n = field('Notițe', p.notes); n.style.gridColumn = '1 / -1'; n.lastChild.style.whiteSpace = 'pre-wrap'; }
    if (!grid.children.length) grid.append(el('span', 'sub', '—'));
    dateKids = [grid];
  } else {
    const form = el('div', 'fgrid'), inp = {};
    PROFILE_FIELDS.forEach(([k, label]) => {
      if (k === 'birth' || k === 'death') {
        const dp = datePick(p[k] || '', label); inp[k] = dp; const lab = el('div', 'flab'); lab.append(el('span', 'sub', label), dp); form.append(lab);
        return;
      }
      const i = el('input', 'field'); i.value = p[k] || ''; i.maxLength = 120;
      inp[k] = i; const lab = el('label', 'flab'); lab.append(el('span', 'sub', label), i); form.append(lab);
    });
    // decesul nu poate fi înaintea nașterii: calendarul îl limitează (serverul avertizează oricum)
    const syncMin = () => { if (inp.death) inp.death.setMin(inp.birth.val()); };
    inp.birth.addEventListener('change', syncMin); syncMin();
    const sex = el('select', 'field'); sex.append(new Option('—', ''), new Option('Bărbat', 'm'), new Option('Femeie', 'f')); sex.value = p.sex || '';
    const slab = el('label', 'flab'); slab.append(el('span', 'sub', 'Sex'), sex); form.append(slab);
    const notes = el('textarea', 'field'); notes.value = p.notes || ''; notes.maxLength = 4000; notes.rows = 3;
    const nlab = el('label', 'flab'); nlab.style.gridColumn = '1 / -1'; nlab.append(el('span', 'sub', 'Notițe'), notes); form.append(nlab);

    const save = el('button', 'btn pri sm', 'Salvează'), dirtyHint = el('span', 'sub', '● modificări nesalvate'); dirtyHint.hidden = true; FAM.dirty = false;
    const dirty = () => { FAM.dirty = true; dirtyHint.hidden = false; tDate.classList.add('dirty'); };   // ● și pe tab: modificările nu se pierd la trecerea pe alt tab, dar se văd
    form.addEventListener('input', dirty); form.addEventListener('change', dirty);
    save.onclick = async () => {
      const b = { sex: sex.value, notes: notes.value }; PROFILE_FIELDS.forEach(([k]) => { b[k] = inp[k].val ? inp[k].val() : inp[k].value; });
      try { const r = await apiJ('/api/people/' + p.id, 'PATCH', b); if (r.warnings.length) toast(r.warnings.join(' '), 7000); else toast('Salvat.'); await famChanged(); } catch (e) { toast(e.message, 6000); }
    };
    const more = el('div', 'row pp-more');                     // acțiuni rare / distructive
    const others = FAM.g.people.filter(o => o.id !== p.id);
    if (others.length) {                                     // unirea (mutată din vechea fereastră): fețele, relațiile și câmpurile goale trec la cealaltă persoană
      const mg = el('select', 'field'); mg.setAttribute('aria-label', 'Unește cu'); mg.append(new Option('Unește cu…', ''), ...others.sort(byFamName).map(o => new Option(personName(o) + (famYears(o) ? ' (' + famYears(o) + ')' : ''), o.id)));
      mg.onchange = async () => {
        const into = +mg.value; mg.value = ''; if (!into) return; const target = FAM.by.get(into);
        if (!await ask({ body: `Unești „${personName(p)}” cu „${personName(target)}”? Nu se poate desface.`, ok: 'Unește', danger: true })) return;
        try { await impPost('/api/people/merge', { from: p.id, into }); if (S.person && S.person.id === p.id) S.person = null; FAM.id = into; await famChanged(); refilter(); } catch (e) { toast(e.message, 6000); }
      };
      more.append(mg);
    }
    if (ME && ME.role === 'admin') {
      const del = el('button', 'btn bad sm', 'Șterge persoana'); del.style.marginLeft = 'auto';
      del.onclick = async () => {
        if (!await ask({ body: `Ștergi „${personName(p)}” și relațiile ei? Pozele nu se modifică.`, ok: 'Șterge', danger: true })) return;
        try { await api('/api/people/' + p.id, { method: 'DELETE' }); closeProfile(); await loadPeople(); await famChanged(); refilter(); } catch (e) { toast(e.message, 6000); }
      };
      more.append(del);
    }
    const saveRow = el('div', 'row'); saveRow.style.gap = '8px'; saveRow.append(save, dirtyHint);
    dateKids = [pick, form, saveRow, ...(more.children.length ? [more] : [])];
  }

  const rels = el('div', 'rgrid'); fillRels(rels, p); FAM.relsBox = rels;
  FAM.placesBox = null; const panels = [panel('date', ...dateKids)];
  if (tPlaces) { FAM.placesBox = el('div', 'rsec'); FAM.placesBox.append(loadingNode('Se încarcă…')); panels.push(panel('places', FAM.placesBox)); }
  panels.push(panel('rels', rels));
  const pnl = el('div', 'pp-panels'); pnl.append(...panels); body.replaceChildren(head, bar, pnl); tabKeys(bar, famTab); famTab(FAM.tab || 'date');
}

// Fotografia de profil: decupajele fețelor persoanei (cele mai bune întâi); clic = devine avatarul. „Automat” revine la alegerea implicită.
async function famAvatarPicker(p, box) {
  box.replaceChildren(loadingNode('Se încarcă…'));
  let r; try { r = await api(`/api/people/${p.id}/faces`); } catch (e) { box.replaceChildren(el('span', 'sub', e.message)); return; }
  if (FAM.id !== p.id || !box.isConnected) return;
  const choose = async face => {
    try { await apiJ(`/api/people/${p.id}/avatar`, 'POST', { face }); box.hidden = true; await famAvatarChanged(); toast(face === null ? 'Fotografia de profil: alegere automată.' : 'Fotografia de profil a fost schimbată.'); }
    catch (e) { toast(e.message, 6000); }
  };
  const list = el('div', 'avlist'); list.setAttribute('role', 'group'); list.setAttribute('aria-label', 'Fețele persoanei');
  r.faces.forEach(x => {
    const b = el('button', 'avopt' + (x.id === r.current ? ' on' : '')), im = el('img'); b.type = 'button'; b.setAttribute('aria-pressed', String(x.id === r.current)); im.src = '/api/face/' + x.id; im.alt = ''; im.loading = 'lazy';
    const when = x.taken ? new Date(x.taken * 1000).toLocaleDateString(LOCALE) : ''; b.title = [x.name, when].filter(Boolean).join(' · ') || 'Față'; b.setAttribute('aria-label', b.title); b.setAttribute('aria-pressed', String(x.id === r.current));
    b.onclick = () => choose(x.id); b.append(im); list.append(b);
  });
  const auto = el('button', 'btn sm', 'Automat'); auto.type = 'button'; auto.title = 'Folosește cea mai mare și mai clară față'; auto.onclick = () => choose(null);
  box.replaceChildren(el('div', 'sub', r.faces.length > 1 ? 'Alege fața care apare ca fotografie de profil:' : 'Persoana are o singură față detectată.'), list, auto);
}
// după schimbarea avatarului: se reîmprospătează doar imaginea din antet (formularul rămâne cu ce ai scris), panoul și arborele
async function famAvatarChanged() {
  await famLoad(); await loadPeople();
  const p = FAM.by.get(FAM.id), old = FAM.avatarEl;
  if (p && old && old.isConnected) { const n = avatar(p, 'pbig'); old.replaceWith(n); FAM.avatarEl = n; }
  if ($('#tree').classList.contains('open')) renderTree();
}

// „Locații vizitate”: țări -> localități în care apare persoana (din localitatea pozelor ei, calculată din GPS). Un clic filtrează galeria pe persoană + loc.
// Compact oricâte locații ar fi: acordeon pe țări, localitățile ca chip-uri pe rânduri (primele CAP, restul la cerere), căutare și înălțime plafonată.
async function famPlaces(p, box) {
  let r; try { r = await api(`/api/people/${p.id}/places`); } catch (e) { if (FAM.id === p.id && box.isConnected) box.replaceChildren(el('span', 'sub', e.message)); return; }
  if (FAM.id !== p.id || !box.isConnected) return;                       // între timp s-a deschis altă fișă
  const CAP = 10, nf = n => n.toLocaleString(LOCALE);
  const span = (a, b) => !a ? '' : (!b || a.slice(0, 4) === b.slice(0, 4) ? (a === b ? fmtYm(a) : a.slice(0, 4)) : a.slice(0, 4) + '–' + b.slice(0, 4));
  const nCity = r.countries.reduce((s, c) => s + c.cities.length, 0);
  if (!r.countries.length) { box.replaceChildren(el('span', 'sub', 'Nicio locație cunoscută (pozele nu au GPS).')); return; }
  const sum = el('div', 'sub loc-sum', [tr(`${nf(r.countries.length)} țări · ${nf(nCity)} localități`), tr(`${nf(r.total - r.no_place)} poze`)].join(' · '));
  const list = el('div', 'loc-list'); list.setAttribute('role', 'list'); list.setAttribute('aria-label', 'Locații vizitate');
  const rows = r.countries.map((c, i) => {
    const det = el('details', 'loc-c'), sm = el('summary'), cb = el('button', 'chip', c.country); det.setAttribute('role', 'listitem');
    det.open = i === 0 || nCity <= 12; det.dataset.open = det.open ? '1' : '';
    cb.type = 'button'; cb.title = 'Arată pozele din această țară'; cb.onclick = e => { e.preventDefault(); showPerson(p, { type: 'country', key: c.cc, label: c.country }); };
    sm.append(cb, el('span', 'sub', [tr(`${nf(c.n)} poze`), span(c.first, c.last)].filter(Boolean).join(' · ')));
    const chips = el('div', 'loc-chips'), items = c.cities.map((t, j) => {
      const b = el('button', 'chip loc-city', t.city); b.type = 'button'; b.title = [tr(`${nf(t.n)} poze`), span(t.first, t.last)].filter(Boolean).join(' · ');
      b.append(el('span', 'loc-n', nf(t.n))); b.onclick = () => showPerson(p, { type: 'city', key: t.key, label: `${t.city}, ${c.country}` }); return { b, name: plain(t.city), j };
    });
    chips.append(...items.map(x => x.b));
    const more = c.cities.length > CAP ? el('button', 'chip loc-more') : null; let all = false;
    const paint = q => items.forEach(x => { x.b.hidden = q ? !x.show : !all && x.j >= CAP; });
    if (more) { more.type = 'button'; more.onclick = () => { all = !all; paint(''); more.textContent = tr(all ? 'Arată mai puține' : `+ ${nf(c.cities.length - CAP)} localități`); }; more.textContent = tr(`+ ${nf(c.cities.length - CAP)} localități`); chips.append(more); }
    paint(''); det.append(sm, chips);
    return { det, name: plain(c.country), items, more, paint };
  });
  list.append(...rows.map(x => x.det));
  const parts = [sum];
  if (nCity > 12) {                                                      // căutarea apare doar când lista e lungă
    const q = el('input', 'field loc-q'); q.type = 'search'; q.placeholder = 'Caută o țară sau o localitate…'; q.setAttribute('aria-label', 'Caută o țară sau o localitate');
    q.oninput = () => { const s = plain(q.value.trim());
      rows.forEach(x => { const cm = !s || x.name.includes(s); x.items.forEach(i => { i.show = cm || i.name.includes(s); }); const hit = cm || x.items.some(i => i.show);
        x.det.hidden = !hit; if (x.more) x.more.hidden = !!s; x.paint(s); x.det.open = s ? true : x.det.dataset.open === '1'; }); };
    parts.push(q);
  }
  parts.push(list);
  if (r.no_place) parts.push(el('span', 'sub', tr(`+ ${nf(r.no_place)} poze fără locație`)));
  box.replaceChildren(...parts);
}
const fmtYm = ym => new Date(+ym.slice(0, 4), +ym.slice(5, 7) - 1, 1).toLocaleDateString(LOCALE, { month: 'short', year: 'numeric' });

async function openProfile(id) {
  try { await famLoad(); } catch (e) { toast(e.message, 5000); return; }
  FAM.id = id; FAM.tab = 'date'; renderProfile(); $('#pprof').classList.add('open');
}
function closeProfile() { $('#pprof').classList.remove('open'); FAM.dirty = false; }
$('#pprofClose').onclick = async () => { if (await famLeave()) closeProfile(); };
$('#pprof').addEventListener('click', async e => { if (e.target.id === 'pprof' && await famLeave()) closeProfile(); });

// ---------- acțiuni din panoul „Persoane”: persoană nouă, import GEDCOM ----------
async function famNewPerson() {
  const n = await askText('Numele persoanei noi:', { ok: 'Creează' }); if (!n) return;
  try { const r = await apiJ('/api/people', 'POST', { name: n }); await famChanged(); openProfile(r.id); } catch (e) { toast(e.message, 6000); }
}
async function famImportGedcom(f) {
  if (!await ask({ body: 'Importul adaugă persoane NOI din fișier (nu le unește cu cele existente). Continui?', ok: 'Importă' })) return;
  try {
    const r = await api('/api/people/gedcom', { method: 'POST', headers: { 'Content-Type': 'text/plain' }, body: f });
    toast(`Import: ${r.people} persoane, ${r.relations} relații.`, 6000);
    if (r.skipped.length) await ask({ body: 'Nu s-au putut prelua:\n' + r.skipped.slice(0, 20).join('\n') + (r.skipped.length > 20 ? `\n… și încă ${r.skipped.length - 20}` : ''), cancel: null });
    await famChanged();
  } catch (err) { toast(err.message, 8000); }
}
