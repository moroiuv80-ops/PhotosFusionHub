// ---------- arborele genealogic ----------
// Aranjament „clepsidră” în jurul unei persoane: strămoșii deasupra, descendenții dedesubt, partenerii alături, frații în același rând.
// SVG simplu (fără librării), cu panoramare și zoom prin viewBox. Datele vin din FAM (family.js).
const TREE = { root: null, up: 3, down: 2, vb: null, bounds: null, mode: 'hourglass' };   // mode: hourglass | extended | timeline
const TW = 204, TH = 68, TGX = 40, TGY = 56, TMAX = 400;       // lățimea / înălțimea nodului, goluri, limita de noduri afișate
const SVGNS = 'http://www.w3.org/2000/svg';
const sv = (tag, attrs, parent) => { const e = document.createElementNS(SVGNS, tag); for (const k in attrs) e.setAttribute(k, attrs[k]); if (parent) parent.append(e); return e; };

// Pozițiile nodurilor: Map id -> { x, y } (colțul stânga-sus). `row` = generația relativă la rădăcină.
function treeLayout(root, up, down) {
  const g = FAM.g, pos = new Map();
  const kids = id => [...new Set(g.parents.filter(e => e.parent === id).map(e => e.child))].map(i => FAM.by.get(i)).filter(Boolean).sort((a, b) => (a.birth || '9').localeCompare(b.birth || '9')).map(p => p.id);
  const mates = id => g.partners.filter(x => x.a === id || x.b === id).map(x => x.a === id ? x.b : x.a).filter(i => FAM.by.has(i));
  const dads = id => g.parents.filter(e => e.child === id).map(e => e.parent).filter(i => FAM.by.has(i));
  const unit = TW + TGX;

  // descendenți: rândul unității = persoana + partenerii ei; copiii sub rând, centrați
  const used = new Set();
  const desc = (id, row, left, d) => {
    used.add(id);
    const ms = mates(id).filter(m => !used.has(m)); ms.forEach(m => used.add(m));
    const rowW = (1 + ms.length) * unit;
    const ch = d < down ? kids(id).filter(c => !used.has(c)) : [];
    let cw = 0; const placed = [];
    for (const c of ch) { if (used.has(c)) continue; const r = desc(c, row + 1, left + cw, d + 1); placed.push(r); cw += r.w; }
    const w = Math.max(rowW, cw), rowLeft = left + (w - rowW) / 2;
    [id, ...ms].forEach((m, i) => pos.set(m, { x: rowLeft + i * unit, y: row * (TH + TGY) }));
    if (placed.length) { const shift = (w - cw) / 2; placed.forEach(r => r.move(shift)); }
    return { w, move: dx => { [id, ...ms].forEach(m => { pos.get(m).x += dx; }); placed.forEach(r => r.move(dx)); } };
  };
  desc(root, 0, 0, 0);

  // strămoși: fiecare persoană stă centrată sub părinții ei; lățimea = suma lățimilor părinților
  const seen = new Set([root, ...pos.keys()]);
  const anc = (id, row, left, d) => {
    const ps = d < up ? dads(id).filter(p => !seen.has(p)) : []; ps.forEach(p => seen.add(p));
    if (!ps.length) { pos.set(id, { x: left, y: row * (TH + TGY) }); return { w: unit, cx: left + TW / 2 }; }
    let w = 0; const rs = ps.map(p => { const r = anc(p, row - 1, left + w, d + 1); w += r.w; return r; });
    const cx = (rs[0].cx + rs[rs.length - 1].cx) / 2; pos.set(id, { x: cx - TW / 2, y: row * (TH + TGY) });
    return { w: Math.max(w, unit), cx };
  };
  const rootPos = pos.get(root), parents = dads(root);
  if (up > 0 && parents.length) {
    const tmp = new Map(pos); pos.clear();
    anc(root, 0, 0, 0);
    const placedAnc = new Map(pos); pos.clear();
    const dx = tmp.get(root).x - placedAnc.get(root).x;
    tmp.forEach((v, k) => pos.set(k, v));
    placedAnc.forEach((v, k) => { if (k !== root) pos.set(k, { x: v.x + dx, y: v.y }); });
  }
  // frații în rândul rădăcinii, la stânga rândului ei
  const sibs = [...new Set(g.parents.filter(e => dads(root).includes(e.parent) && e.child !== root).map(e => e.child))].filter(i => FAM.by.has(i) && !pos.has(i));
  let left = Math.min(...[...pos.values()].filter(v => v.y === rootPos.y).map(v => v.x));
  sibs.reverse().forEach(s => { left -= unit; pos.set(s, { x: left, y: rootPos.y }); });
  return pos;
}


// Arbore extins: toate rudele conectate (unchi, veri, nepoți...). Rând = generația față de rădăcină; în rând, familiile stau lângă părinții lor.
function treeLayoutExtended(root) {
  const g = FAM.g, unit = TW + TGX, gen = new Map([[root, 0]]), q = [root];
  const adj = id => [...g.parents.filter(e => e.parent === id).map(e => [e.child, 1]), ...g.parents.filter(e => e.child === id).map(e => [e.parent, -1]),
    ...g.partners.filter(x => x.a === id || x.b === id).map(x => [x.a === id ? x.b : x.a, 0])].filter(([i]) => FAM.by.has(i));
  while (q.length && gen.size <= TMAX) { const id = q.shift(); for (const [o, d] of adj(id)) if (!gen.has(o)) { gen.set(o, gen.get(id) + d); q.push(o); } }
  const rows = new Map(); gen.forEach((r, id) => (rows.get(r) || rows.set(r, []).get(r)).push(id));
  const pos = new Map(), by = id => FAM.by.get(id).birth || '9', ps = id => g.parents.filter(e => e.child === id).map(e => e.parent);
  [...rows.keys()].sort((a, b) => a - b).forEach(r => {
    // cheia unui om = media x a părinților deja plasați (sau a partenerului); apoi anul nașterii
    const mates = id => g.partners.filter(x => x.a === id || x.b === id).map(x => x.a === id ? x.b : x.a);
    const own = id => { const xs = ps(id).filter(p => pos.has(p)).map(p => pos.get(p).x); return xs.length ? xs.reduce((a, b) => a + b) / xs.length : null; };
    const key = id => own(id) ?? mates(id).map(own).find(k => k != null) ?? 1e9;
    const left = new Set(rows.get(r)), units = [];
    rows.get(r).slice().sort((a, b) => by(a).localeCompare(by(b))).forEach(id => {
      if (!left.has(id)) return; left.delete(id);
      const m = mates(id).filter(i => left.has(i)); m.forEach(i => left.delete(i)); units.push([id, ...m]);
    });
    // unitatea stă la media cheilor membrilor: un cuplu cu părinți în ramuri diferite ajunge la mijloc
    const ukey = u => { const ks = u.map(i => own(i)).filter(k => k != null); return ks.length ? ks.reduce((a, b) => a + b) / ks.length : key(u[0]); };
    units.sort((a, b) => ukey(a) - ukey(b));
    const order = units.flat(); order.forEach((id, i) => pos.set(id, { x: (i - order.length / 2) * unit, y: r * (TH + TGY) }));
  });
  return pos;
}

// Repere istorice (web/data/events.json, din Wikidata): undefined = încă neîncărcate, [] = indisponibile.
let TREE_EV;
const treeEventsOn = () => { try { return localStorage.getItem('pfh_tree_events') !== '0'; } catch (e) { return true; } };
async function treeEventsLoad() {
  if (TREE_EV !== undefined) return TREE_EV;
  try { const r = await fetch('/static/data/events.json'); TREE_EV = r.ok ? (await r.json()).events || [] : []; } catch (e) { TREE_EV = []; }
  return TREE_EV;
}
// Avatar mic pentru cronologie: fața aleasă (sau silueta) într-un cerc cu inel, ca pe cardurile arborelui.
function treeMiniAvatar(p, cx, cy, r, parent) {
  sv('circle', { cx, cy, r: r + 2, class: 'tring' }, parent);
  if (p.face != null) { sv('image', { href: '/api/face/' + p.face, x: cx - r, y: cy - r, width: 2 * r, height: 2 * r, 'clip-path': 'url(#tclip)', preserveAspectRatio: 'xMidYMid slice' }, parent); return; }
  const s = r / 22, g = sv('g', { transform: `translate(${cx - 31 * s},${cy - 34 * s}) scale(${s})` }, parent);
  sv('circle', { cx: 31, cy: 34, r: 22, class: 'tsil' }, g); sv('circle', { cx: 31, cy: 29, r: 6.5, class: 'tsilf' }, g); sv('path', { d: 'M19 49c1-7.5 6.5-11 12-11s11 3.5 12 11z', class: 'tsilf' }, g);
}

// Cronologie: câte o bară pe persoană, de la naștere la deces (sau până azi, estompat), cu poza de profil la început. Axa X = anul.
// Deasupra, banda de repere istorice (cele mai importante câștigă locul); liniile subțiri coboară prin rândurile oamenilor.
function treeTimeline(svg) {
  const ppl = FAM.g.people, yr = s => { const y = parseInt((s || '').slice(0, 4)); return y > 0 ? y : null; };
  const now = new Date().getFullYear(), dated = ppl.filter(p => yr(p.birth) != null).sort((a, b) => (a.birth).localeCompare(b.birth));
  const y0 = dated.length ? yr(dated[0].birth) : now - 100, PX = 9, RH = 36, BH = 26, X = y => (y - y0) * PX, row = new Map();
  const maxY = Math.max(now, ...dated.map(p => yr(p.death) || 0));
  const defs = sv('defs', {}, svg); sv('circle', { cx: .5, cy: .5, r: .5 }, sv('clipPath', { id: 'tclip', clipPathUnits: 'objectBoundingBox' }, defs));
  // repere: cele din intervalul familiei, pe 3 rânduri; un reper care se suprapune cu unul mai important deja așezat se omite
  const EVR = 3, EVH = 15, evTop = 24, evOn = treeEventsOn() && Array.isArray(TREE_EV) && TREE_EV.length > 0;
  const placed = [];
  if (evOn) {
    const free = Array.from({ length: EVR }, () => []);
    TREE_EV.filter(e => e.y >= y0 && e.y <= maxY).sort((a, b) => b.w - a.w || a.y - b.y).forEach(e => {
      let t = e[LANG === 'ro' ? 'ro' : 'en'] || e.en || e.ro; if (t.length > 42) t = t.slice(0, 41) + '…';
      const x = X(e.y + ((e.m || 1) - 1) / 12), x2 = x + 6 + (String(e.y).length + 1 + t.length) * 6.4, r = free.findIndex(l => l.every(([a, b]) => x2 + 6 < a || x > b + 6));
      if (r >= 0) { free[r].push([x, x2]); placed.push({ e, t, x, r }); }
    });
  }
  const top = 34 + (evOn ? EVR * EVH + 8 : 0);
  const axis = sv('g', { class: 'taxis' }, svg), bottom = top + (dated.length + 1) * RH;
  for (let y = Math.ceil(y0 / 10) * 10; y <= maxY; y += 10) {
    sv('path', { d: `M${X(y)},${top - 6} V${bottom}`, class: y % 50 ? 'tminor' : 'tmajor' }, axis);
    if (!(y % 50)) sv('text', { x: X(y) + 4, y: 16 }, axis).textContent = y;
  }
  const evg = sv('g', { class: 'tev' }, svg);
  placed.forEach(({ e, t, x, r }) => {
    const y = evTop + r * EVH, g = sv('g', {}, evg), when = e.end ? `${e.y}–${e.end}` : e.y;
    sv('path', { d: `M${x},${y + 4} V${bottom}`, class: 'tevline' }, g);
    if (e.end) sv('rect', { x, y: y + 12, width: Math.max((e.end - e.y) * PX, 3), height: 2, rx: 1, class: 'tevspan' }, g);
    sv('circle', { cx: x, cy: y + 4, r: 3, class: 'tevdot' }, g);
    sv('text', { x: x + 6, y: y + 8, class: 'tevtxt' }, g).textContent = `${e.y} ${t}`;
    sv('title', {}, g).textContent = `${when} · ${e[LANG === 'ro' ? 'ro' : 'en'] || e.en || e.ro}`;
  });
  dated.forEach((p, i) => row.set(p.id, top + i * RH));
  const links = sv('g', { class: 'tedges' }, svg);   // părinte → copil: linie verticală la anul nașterii copilului
  FAM.g.parents.forEach(e => { const a = row.get(e.parent), b = row.get(e.child); if (a != null && b != null) sv('path', { d: `M${X(yr(FAM.by.get(e.child).birth))},${a + BH} V${b}` }, links); });
  const bar = (p, y, x1, x2, dim) => {
    const n = sv('g', { class: 'tbar ' + (p.sex || '') + (dim ? ' dim' : '') + (p.id === TREE.root ? ' root' : ''), tabindex: 0, role: 'button' }, svg);
    const yrs = famYears(p), label = personName(p) + (yrs ? ' · ' + yrs : ''), w = Math.max(x2 - x1, BH), out = w < label.length * 7 + BH + 16, tx = x1 + BH + 6;
    sv('rect', { x: x1, y, width: w, height: BH, rx: BH / 2 }, n);
    treeMiniAvatar(p, x1 + BH / 2, y + BH / 2, BH / 2 - 2, n);
    sv('text', { x: out ? x1 + w + 6 : tx, y: y + 17 }, n).textContent = label;   // bara prea îngustă: eticheta în dreapta ei
    n.labelEnd = (out ? x1 + w + 6 : tx) + label.length * 7;
    sv('title', {}, n).textContent = personName(p) + (yrs ? ' · ' + yrs : '');
    const act = () => { if (TREE.moved) return; TREE.root = p.id; closeTree(); openProfile(p.id); };
    n.addEventListener('click', act); n.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); act(); } });
  };
  dated.forEach(p => { const b = yr(p.birth), d = yr(p.death); bar(p, row.get(p.id), X(b), X(d ?? now), d == null); });
  const endX = Math.max(X(maxY), ...[...svg.querySelectorAll('.tbar')].map(n => n.labelEnd), ...placed.map(v => v.x + 6 + (String(v.e.y).length + 1 + v.t.length) * 6.4));
  TREE.bounds = { x: -20, y: -10, w: endX + 40, h: top + dated.length * RH + 20 };
}

function treeEdges(pos, svg) {
  const g = FAM.g;
  const edges = sv('g', { class: 'tedges' }, svg);
  const byChild = new Map();
  g.parents.forEach(e => { if (pos.has(e.parent) && pos.has(e.child)) (byChild.get(e.child) || byChild.set(e.child, []).get(e.child)).push(e.parent); });
  // fiecare familie (set de părinți) are banda ei în golul de deasupra rândului copiilor, ca familiile diferite să nu se contopească
  const fam = new Map(), famKey = ps => [...ps].sort().join();
  byChild.forEach((ps, c) => { const cp = pos.get(c), f = fam.get(cp.y) || fam.set(cp.y, new Map()).get(cp.y), k = famKey(ps); f.set(k, Math.min(f.get(k) ?? Infinity, cp.x)); });
  byChild.forEach((ps, c) => {
    const cp = pos.get(c), above = ps.filter(p => pos.get(p).y < cp.y); if (!above.length) return;
    // magistrală: din fiecare părinte în jos, din copil în sus, legate printr-o linie orizontală între ei
    const lanes = [...fam.get(cp.y)].sort((a, b) => a[1] - b[1]), busY = cp.y - TGY * (lanes.findIndex(([k]) => k === famKey(ps)) + 1) / (lanes.length + 1), cx = cp.x + TW / 2;
    const xs = [cx, ...above.map(p => pos.get(p).x + TW / 2)];
    const adopt = g.parents.some(e => e.child === c && e.kind === 'adoptive' && above.includes(e.parent));   // copil adoptiv: tulpina lui punctată, cu iconiță
    if (adopt) { sv('path', { d: `M${cx},${cp.y} V${busY}`, class: 'tadopt' }, edges); relBadge(edges, cx, (busY + cp.y) / 2, 'adoptive', false, tr('adoptiv')); }
    sv('path', { d: `${adopt ? '' : `M${cx},${cp.y} V${busY} `}M${Math.min(...xs)},${busY} H${Math.max(...xs)} ` + above.map(p => `M${pos.get(p).x + TW / 2},${busY} V${pos.get(p).y + TH}`).join(' ') }, edges);
  });
  g.partners.forEach(x => {
    const a = pos.get(x.a), b = pos.get(x.b); if (!a || !b || a.y !== b.y) return;
    const [l, r] = a.x < b.x ? [a, b] : [b, a];
    sv('path', { d: `M${l.x + TW},${l.y + TH / 2} H${r.x}`, class: x.kind === 'married' ? 'tmarried' : 'tpartner' }, edges);
    relBadge(edges, (l.x + TW + r.x) / 2, l.y + TH / 2, x.kind === 'married' ? 'married' : 'partner', !!x.end, relNote('partner', x));
  });
}

// (prenume, nume): din fișă; altfel numele afișat împărțit la ultimul spațiu.
// Vârsta la data vizualizării (sau la deces). Datele pot fi parțiale (AAAA, AAAA-LL): atunci rezultatul e aproximativ (~).
// Fără naștere sau cu date contradictorii -> null; fără deces și peste 115 ani -> null (deces probabil necunoscut, nu afirmăm nimic).
function treeAge(p, now = new Date()) {
  const pd = s => { const m = /^(\d{4})(?:-(\d{2}))?(?:-(\d{2}))?/.exec(s || ''); return m ? { y: +m[1], m: m[2] ? +m[2] : 0, d: m[3] ? +m[3] : 0 } : null; };
  const b = pd(p.birth), dd = pd(p.death), e = dd || { y: now.getFullYear(), m: now.getMonth() + 1, d: now.getDate() };
  if (!b || b.y < 1) return null;
  const exact = !!(b.m && b.d && e.m && e.d), bm = b.m || 1, bd = b.d || 1, em = e.m || 1, ed = e.d || 1;
  const months = (e.y - b.y) * 12 + (em - bm) - (ed < bd ? 1 : 0);
  if (months < 0 || (!dd && months >= 116 * 12)) return null;
  return months < 24 ? { n: months, unit: 'm', approx: !exact, dead: !!dd } : { n: Math.floor(months / 12), unit: 'y', approx: !exact, dead: !!dd };
}
function treeAgeText(a) {
  if (!a) return '';
  const u = a.unit === 'm' ? (a.n === 1 ? tr('1 lună') : tr(`${a.n} luni`)) : (a.n === 1 ? tr('1 an') : tr(`${a.n} ani`));
  return (a.dead ? '† ' : '') + (a.approx ? '~' : '') + u;
}
// pictograme de relație (căi în grila 24×24, desenate cu contur): inele = căsătoriți, inimă = parteneri, mână cu inimă = adoptiv
const REL_ICON = {
  married: '<circle cx="9" cy="12" r="5"/><circle cx="15" cy="12" r="5"/>',
  partner: '<path d="M12 20s-7-4.4-9-9c-1.3-3 .5-6 3.5-6 2 0 3.5 1 5.5 3 2-2 3.5-3 5.5-3 3 0 4.8 3 3.5 6-2 4.6-9 9-9 9z"/>',
  adoptive: '<path d="M12 11.5s-4-2.4-4-5a2.3 2.3 0 014-1.5 2.3 2.3 0 014 1.5c0 2.600-4 5-4 5z"/><path d="M3 15c3 0 4 3 7 3h4c1.5 0 2.5-1 2.5-2M21 14l-4 3.5"/>',
};
function relBadge(parent, cx, cy, kind, ended, tip) {
  const g = sv('g', { class: 'trel ' + kind + (ended ? ' ended' : ''), transform: `translate(${cx},${cy})` }, parent);
  sv('circle', { r: 12 }, g);
  const ic = sv('g', { transform: 'translate(-9,-9) scale(.75)' }, g); ic.innerHTML = REL_ICON[kind] + (ended ? '<path d="M4 4l16 16" class="tslash"/>' : '');
  sv('title', {}, g).textContent = tip;
}
function nameLines(p) {
  if (p.first_name || p.last_name) return [p.first_name, p.last_name];
  const n = personName(p), i = n.lastIndexOf(' ');
  return i < 0 ? ['', n] : [n.slice(0, i), n.slice(i + 1)];
}
const TX = 64, TEXT_W = TW - TX - 10;

function renderTree() {
  const fits = [];
  const host = $('#treeHost'), g = FAM.g; host.replaceChildren();
  const sel = $('#treeRoot'), list = g.people.slice().sort(byFamName);
  sel.replaceChildren(...list.map(p => new Option(personName(p), p.id)));
  if (!FAM.by.has(TREE.root)) TREE.root = (list.find(p => g.parents.some(e => e.parent === p.id || e.child === p.id)) || list[0] || {}).id;
  if (TREE.root == null) { host.append(el('div', 'sub', 'Nu există persoane în arbore. Adaugă din fereastra „Persoane”.')); return; }
  sel.value = TREE.root;
  $('#treeUp').parentElement.hidden = $('#treeDown').parentElement.hidden = TREE.mode !== 'hourglass'; $('#treeRoot').parentElement.hidden = TREE.mode === 'timeline';
  $('#treeEvWrap').hidden = TREE.mode !== 'timeline'; $('#treeEv').checked = treeEventsOn();
  if (TREE.mode === 'timeline') {
    if (treeEventsOn() && TREE_EV === undefined) { treeEventsLoad().then(() => { if ($('#tree').classList.contains('open') && TREE.mode === 'timeline') renderTree(); }); return; }   // reperele se încarcă o singură dată
    const svg = sv('svg', { class: 'tsvg', role: 'group', 'aria-label': 'Cronologie' }); treeTimeline(svg);
    if (!FAM.g.people.some(p => parseInt((p.birth || '').slice(0, 4)) > 0)) { host.append(el('div', 'sub', 'Nicio persoană cu dată de naștere. Adaug-o din fișa persoanei.')); return; }
    TREE.vb = TREE.vb || { ...TREE.bounds }; host.append(svg); treeApplyVb(svg); treePan(svg); return;
  }
  const pos = TREE.mode === 'extended' ? treeLayoutExtended(TREE.root) : treeLayout(TREE.root, TREE.up, TREE.down);
  if (pos.size > TMAX) { host.append(el('div', 'sub', `Arborele are ${pos.size} persoane: scade numărul de generații.`)); return; }
  const xs = [...pos.values()], minX = Math.min(...xs.map(v => v.x)), maxX = Math.max(...xs.map(v => v.x)) + TW, minY = Math.min(...xs.map(v => v.y)), maxY = Math.max(...xs.map(v => v.y)) + TH;
  TREE.bounds = { x: minX - 40, y: minY - 40, w: maxX - minX + 80, h: maxY - minY + 80 };
  TREE.vb = TREE.vb || { ...TREE.bounds };
  const svg = sv('svg', { class: 'tsvg', role: 'group', 'aria-label': 'Arbore genealogic' });
  const defs = sv('defs', {}, svg); sv('circle', { cx: .5, cy: .5, r: .5 }, sv('clipPath', { id: 'tclip', clipPathUnits: 'objectBoundingBox' }, defs));
  sv('rect', { width: TW, height: TH, rx: 10 }, sv('clipPath', { id: 'tcardclip' }, defs));
  // adâncime: cardurile plutesc deasupra fundalului (umbră în două straturi); la hover/focus se ridică mai mult
  [['tshadow', 4, 9, 'tshadow-a'], ['tshadow-hi', 7, 16, 'tshadow-a']].forEach(([id, dy, blur]) => {
    const fl = sv('filter', { id, x: '-20%', y: '-25%', width: '140%', height: '160%', 'color-interpolation-filters': 'sRGB' }, defs);
    sv('feDropShadow', { dx: 0, dy: Math.round(dy / 3), stdDeviation: Math.round(blur / 6), class: 'tsh-near' }, fl);
    sv('feDropShadow', { dx: 0, dy, stdDeviation: blur / 2, class: 'tsh-far' }, fl);
  });
  treeEdges(pos, svg);
  const nodes = sv('g', {}, svg);
  pos.forEach((v, id) => {
    const p = FAM.by.get(id), n = sv('g', { class: 'tnode ' + (p.sex || '') + (p.death ? ' dead' : '') + (id === TREE.root ? ' root' : ''), transform: `translate(${v.x},${v.y})`, tabindex: 0, role: 'button' }, nodes);
    const yrs = famYears(p); n.setAttribute('aria-label', personName(p) + (yrs ? ', ' + yrs : '') + (treeAgeText(treeAge(p)) ? ', ' + treeAgeText(treeAge(p)) : ''));
    const lift = sv('g', { class: 'tlift' }, n);                           // ridicarea la hover se aplică aici: transform-ul nodului e poziția lui
    sv('rect', { class: 'tcard', width: TW, height: TH, rx: 10 }, lift);
    sv('rect', { class: 'tband', width: 5, height: TH, 'clip-path': 'url(#tcardclip)' }, lift);   // accentul de sex: bandă pe marginea stângă
    sv('circle', { cx: 31, cy: 34, r: 24, class: 'tring' }, lift);
    if (p.face != null) sv('image', { href: '/api/face/' + p.face, x: 9, y: 12, width: 44, height: 44, 'clip-path': 'url(#tclip)', preserveAspectRatio: 'xMidYMid slice' }, lift);
    else { sv('circle', { cx: 31, cy: 34, r: 22, class: 'tsil' }, lift); sv('circle', { cx: 31, cy: 29, r: 6.5, class: 'tsilf' }, lift); sv('path', { d: 'M19 49c1-7.5 6.5-11 12-11s11 3.5 12 11z', class: 'tsilf' }, lift); }
    // prenumele (subțire), numele de familie (îngroșat), anii într-o pastilă; un text prea lung se strânge să încapă
    const nm = personName(p), [given, sur] = nameLines(p);
    const line = (txt, y, cls) => { if (!txt) return; const t = sv('text', { x: TX, y, class: cls }, lift); t.textContent = txt; fits.push(t); };
    line(given, 22, 'tgiven'); line(sur, 40, 'tname');
    if (yrs) { const lab = yrs; sv('rect', { class: 'tpill', x: TX, y: 47, width: Math.round(lab.length * 6.4 + 14), height: 16, rx: 8 }, lift); sv('text', { x: TX + 7, y: 58.5, class: 'tyears' }, lift).textContent = lab; }
    const age = treeAgeText(treeAge(p)); if (age) sv('text', { x: TW - 12, y: 58.5, class: 'tage', 'text-anchor': 'end' }, lift).textContent = age;
    if (id === TREE.root) sv('circle', { cx: TW - 10, cy: 10, r: 3.5, class: 'troot-dot' }, lift);
    sv('title', {}, n).textContent = nm + (yrs ? ' · ' + yrs : '') + (treeAgeText(treeAge(p)) ? ' · ' + treeAgeText(treeAge(p)) : '');
    const act = () => { if (TREE.moved) return; if (id === TREE.root) { closeTree(); openProfile(id); } else { TREE.root = id; TREE.vb = null; renderTree(); } };
    n.addEventListener('click', act);
    n.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); act(); } });
  });
  host.append(svg); treeApplyVb(svg); treePan(svg);
  fits.forEach(t => { try { if (t.getComputedTextLength() > TEXT_W) { t.setAttribute('textLength', TEXT_W); t.setAttribute('lengthAdjust', 'spacingAndGlyphs'); } } catch (e) {} });
}

function treeApplyVb(svg) { const v = TREE.vb; svg = svg || $('#treeHost svg'); if (svg && v) svg.setAttribute('viewBox', `${v.x} ${v.y} ${v.w} ${v.h}`); }
function treeZoom(f, cx, cy) {
  const v = TREE.vb, b = TREE.bounds; if (!v || !b) return;
  const w = Math.min(Math.max(v.w * f, 200), b.w * 4), k = w / v.w, ox = cx ?? v.x + v.w / 2, oy = cy ?? v.y + v.h / 2;
  TREE.vb = { x: ox - (ox - v.x) * k, y: oy - (oy - v.y) * k, w, h: v.h * k }; treeApplyVb();
}
function treePan(svg) {
  let drag = null;
  const scale = () => { const r = svg.getBoundingClientRect(), v = TREE.vb; return Math.max(v.w / r.width, v.h / r.height); };
  svg.addEventListener('pointerdown', e => { drag = { x: e.clientX, y: e.clientY, vx: TREE.vb.x, vy: TREE.vb.y, s: scale() }; TREE.moved = false; });
  svg.addEventListener('pointermove', e => {
    if (!drag) return; const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
    if (!TREE.moved && Math.hypot(dx, dy) < 5) return;
    if (!TREE.moved) { TREE.moved = true; svg.setPointerCapture(e.pointerId); }
    TREE.vb = { ...TREE.vb, x: drag.vx - dx * drag.s, y: drag.vy - dy * drag.s }; treeApplyVb(svg);
  });
  const end = () => { drag = null; setTimeout(() => { TREE.moved = false; }, 0); };
  svg.addEventListener('pointerup', end); svg.addEventListener('pointercancel', end);
  svg.addEventListener('wheel', e => {
    e.preventDefault(); const r = svg.getBoundingClientRect(), s = scale(), v = TREE.vb;
    const cx = v.x + (e.clientX - r.left - (r.width - v.w / s) / 2) * s, cy = v.y + (e.clientY - r.top - (r.height - v.h / s) / 2) * s;
    treeZoom(e.deltaY < 0 ? 0.88 : 1.14, cx, cy);
  }, { passive: false });
}

async function openTree(id) {
  try { await famLoad(); } catch (e) { toast(e.message, 5000); return; }
  TREE.root = id; TREE.vb = null; $('#tree').classList.add('open'); renderTree();   // deschisă întâi: lungimea textului se măsoară doar pe elemente afișate
}
// Ecran complet: fereastra ocupă tot ecranul (clasa .full) și, unde browserul permite, trece în Fullscreen API, ca în vizualizator (lbToggleFull).
async function treeToggleFull(force) {
  const box = $('#tree'), want = force ?? !box.classList.contains('full');
  box.classList.toggle('full', want); $('#treeFull').setAttribute('aria-pressed', want);
  try { if (want && !document.fullscreenElement && box.requestFullscreen) await box.requestFullscreen(); else if (!want && document.fullscreenElement === box) await document.exitFullscreen(); } catch (e) {}
}
document.addEventListener('fullscreenchange', () => { if (!document.fullscreenElement && $('#tree').classList.contains('full')) treeToggleFull(false); });
function closeTree() { if ($('#tree').classList.contains('full')) treeToggleFull(false); $('#tree').classList.remove('open'); }
$('#treeFull').onclick = () => treeToggleFull();
$('#treeClose').onclick = closeTree;
$('#tree').addEventListener('click', e => { if (e.target.id === 'tree') closeTree(); });
$('#treeRoot').onchange = e => { TREE.root = +e.target.value; TREE.vb = null; renderTree(); };
$('#treeMode').onchange = e => { TREE.mode = e.target.value; TREE.vb = null; renderTree(); };
$('#treeEv').onchange = e => { try { localStorage.setItem('pfh_tree_events', e.target.checked ? '1' : '0'); } catch (err) {} TREE.vb = null; renderTree(); };
$('#treeUp').onchange = e => { TREE.up = +e.target.value; TREE.vb = null; renderTree(); };
$('#treeDown').onchange = e => { TREE.down = +e.target.value; TREE.vb = null; renderTree(); };
$('#treeIn').onclick = () => treeZoom(0.8); $('#treeOut').onclick = () => treeZoom(1.25);
$('#treeFit').onclick = () => { TREE.vb = TREE.bounds && { ...TREE.bounds }; treeApplyVb(); };
