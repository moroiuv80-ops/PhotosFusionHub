// ---------- hartă offline: contururi de țări (web/geo/world.json, Natural Earth 50m) + puncte din /api/map ----------
// Proiecție Web Mercator, tragere pentru deplasare, roata pentru zoom. Punctele (celule de ~1 km) se grupează pe o grilă de pixeli.
// Clic pe un grup = filtrul geografic existent (setGeo) și întoarcere în galerie.
const MAP = { world: null, rivers: null, pts: null, cv: null, ctx: null, z: 1, cx: 0, cy: 0, raf: 0, hits: [], drag: null, ready: false, cities: null, cb: null, cseq: 0 };   // cx, cy = centrul în coordonate Mercator normalizate [0,1]
const mapX = lon => (lon + 180) / 360;
const mapY = lat => { const r = Math.max(-85, Math.min(85, lat)) * Math.PI / 180; return (1 - Math.log(Math.tan(r) + 1 / Math.cos(r)) / Math.PI) / 2; };
const mapLon = x => x * 360 - 180;
const mapLat = y => Math.atan(Math.sinh(Math.PI * (1 - 2 * y))) * 180 / Math.PI;
const mapScale = () => 256 * Math.pow(2, MAP.z);                     // pixeli per lume întreagă

async function enterMap() {
  if (S.view === 'map') return; if (S.geo && S.geo.fromMap) { clearLoc(); renderActive(); } clearSel(); closeLb(); hidePill(); showEmpty(''); setView('map'); S.items = []; grid.replaceChildren(); window.scrollTo({ top: 0 });
  const box = $('#mapView'); box.replaceChildren(loadingNode(tr('Se încarcă…')));
  try {
    const [pts, world, rivers] = await Promise.all([api('/api/map'), MAP.world || fetch('/static/geo/world.json').then(r => r.json()), MAP.rivers || fetch('/static/geo/rivers.json').then(r => r.json()).catch(() => [])]);
    if (S.view !== 'map') return; MAP.world = world; MAP.rivers = rivers; MAP.pts = pts;
    MAP.wp = MAP.wp || world.map(mapProj); MAP.rp = MAP.rp || rivers.map(([mz, l]) => [mz, mapProj(l)]); MAP.pp = pts.map(p => ({ x: mapX(p[1]), y: mapY(p[0]), p }));   // proiecția Mercator o singură dată, nu la fiecare cadru
    if (!pts.length) { box.replaceChildren(el('div', 'sub', tr('Nicio poză cu locație'))); return; }
    const cv = el('canvas'); cv.id = 'mapCv'; box.replaceChildren(cv); MAP.cv = cv; MAP.ctx = cv.getContext('2d'); if (!MAP.ready) { mapFit(); MAP.ready = true; } mapBind(cv); mapDraw();
  } catch (e) { box.replaceChildren(el('div', 'sub', e.message)); }
}
// o linie [[lon,lat],…] proiectată o dată: coordonate Mercator normalizate pe care desenul doar le scalează, plus încadrarea (pentru a sări peste ce e în afara ecranului)
function mapProj(line) {
  const a = new Float64Array(line.length * 2); let x0 = 1, x1 = 0, y0 = 1, y1 = 0;
  line.forEach((q, i) => { const x = mapX(q[0]), y = mapY(q[1]); a[2 * i] = x; a[2 * i + 1] = y; if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y; });
  return { a, x0, x1, y0, y1 };
}
const mapInView = r => { const v = MAP.view; return r.x1 >= v[0] && r.x0 <= v[1] && r.y1 >= v[2] && r.y0 <= v[3]; };
// încadrează toate punctele în fereastră
function mapFit() {
  const r = MAP.cv.getBoundingClientRect(); let x0 = 1, x1 = 0, y0 = 1, y1 = 0;
  MAP.pts.forEach(p => { const x = mapX(p[1]), y = mapY(p[0]); x0 = Math.min(x0, x); x1 = Math.max(x1, x); y0 = Math.min(y0, y); y1 = Math.max(y1, y); });
  const span = Math.max(x1 - x0, y1 - y0, 0.002);
  MAP.z = Math.max(0, Math.min(12, Math.log2(Math.min(r.width, r.height) * 0.8 / (span * 256)))); MAP.cx = (x0 + x1) / 2; MAP.cy = (y0 + y1) / 2;
}
function mapSize() {
  const cv = MAP.cv, r = cv.getBoundingClientRect(), d = window.devicePixelRatio || 1;
  if (cv.width !== Math.round(r.width * d) || cv.height !== Math.round(r.height * d)) { cv.width = Math.round(r.width * d); cv.height = Math.round(r.height * d); }
  MAP.ctx.setTransform(d, 0, 0, d, 0, 0); return [r.width, r.height];
}
// ---- aspect „atlas”: paleta vine din variabilele CSS --map-* (app.css), deci urmează tema ----
const mapTone = (css, k) => css.getPropertyValue(k).trim();
function mapTexture(c, ink) {                                          // zgomot fin, regenerat doar când se schimbă tema
  if (MAP.texKey === ink) return MAP.tex;
  const t = document.createElement('canvas'); t.width = t.height = 96; const x = t.getContext('2d'); x.fillStyle = ink;
  for (let i = 0; i < 520; i++) x.fillRect(Math.random() * 96 | 0, Math.random() * 96 | 0, 1, 1);
  MAP.texKey = ink; return (MAP.tex = c.createPattern(t, 'repeat'));
}
// graticulă lat/lon cu pas ales după zoom; etichetele în același format ca în vizualizator (N/S, E/V)
function mapGraticule(c, css, W, H, px, py, sc) {
  const span = 360 * W / sc, step = [30, 10, 5, 2, 1, .5, .2, .1, .05, .01].find(s => span / s >= 5) || .01;
  const lon0 = mapLon(MAP.cx - W / 2 / sc), lon1 = mapLon(MAP.cx + W / 2 / sc), lat1 = mapLat(MAP.cy - H / 2 / sc), lat0 = mapLat(MAP.cy + H / 2 / sc);
  const num = v => String(Math.round(Math.abs(v) * 100) / 100), W_ = LANG === 'ro' ? 'V' : 'W';
  c.strokeStyle = mapTone(css, '--map-grid'); c.fillStyle = mapTone(css, '--map-ink'); c.lineWidth = 1; c.font = '10px system-ui, sans-serif'; c.textBaseline = 'top'; c.textAlign = 'left';
  c.beginPath();
  for (let v = Math.ceil(lon0 / step) * step; v <= lon1; v += step) { const x = Math.round(px(mapX(v))) + .5; c.moveTo(x, 0); c.lineTo(x, H); }
  for (let v = Math.ceil(Math.max(lat0, -84) / step) * step; v <= Math.min(lat1, 84); v += step) { const y = Math.round(py(mapY(v))) + .5; c.moveTo(0, y); c.lineTo(W, y); }
  c.stroke();
  for (let v = Math.ceil(lon0 / step) * step; v <= lon1; v += step) c.fillText(num(v) + '° ' + (v < 0 ? W_ : 'E'), px(mapX(v)) + 3, 12);
  for (let v = Math.ceil(Math.max(lat0, -84) / step) * step; v <= Math.min(lat1, 84); v += step) c.fillText(num(v) + '° ' + (v < 0 ? 'S' : 'N'), 12, py(mapY(v)) + 2);
}
function mapCompass(c, css, W, H) {
  if (W < 420) return; const x = W - 46, y = H - 46;
  c.save(); c.translate(x, y); c.globalAlpha = .85; c.strokeStyle = c.fillStyle = mapTone(css, '--map-ink'); c.lineWidth = 1;
  c.beginPath(); c.arc(0, 0, 11, 0, 6.2832); c.stroke(); c.beginPath();
  for (let k = 0; k < 8; k++) { const a = k * Math.PI / 4, r = k % 2 ? 5 : (k % 4 ? 15 : 24); c[k ? 'lineTo' : 'moveTo'](Math.sin(a) * r, -Math.cos(a) * r); }
  c.closePath(); c.fill(); c.textAlign = 'center'; c.textBaseline = 'bottom'; c.font = '700 10px system-ui, sans-serif'; c.fillText('N', 0, -27); c.restore();
}
// ---- orașe: etichete aduse de la server pentru zona vizibilă (/api/map/cities), cele mai populate primele ----
function mapCitiesLoad() {
  clearTimeout(MAP.ct); MAP.ct = setTimeout(async () => {
    if (S.view !== 'map' || !MAP.cv) return;
    const r = MAP.cv.getBoundingClientRect(), sc = mapScale(), px = 0.15 * r.width / sc, py = 0.15 * r.height / sc;   // cu 15% rezervă, ca tragerea să nu golească harta
    const w = mapLon(MAP.cx - r.width / 2 / sc - px), e = mapLon(MAP.cx + r.width / 2 / sc + px), n = mapLat(MAP.cy - r.height / 2 / sc - py), s = mapLat(MAP.cy + r.height / 2 / sc + py);
    const b = MAP.cb; if (b && b.w <= w && b.e >= e && b.s <= s && b.n >= n && b.z === Math.round(MAP.z)) return;   // zona e deja acoperită la acest nivel
    const key = ++MAP.cseq;
    try { const rows = await api(`/api/map/cities?s=${s.toFixed(3)}&w=${w.toFixed(3)}&n=${n.toFixed(3)}&e=${e.toFixed(3)}&limit=400`); if (key === MAP.cseq) { MAP.cities = rows; MAP.cb = { s, w, n, e, z: Math.round(MAP.z) }; mapLater(); } } catch (e) { /* etichetele sunt decor: fără ele harta merge */ }
  }, 250);
}
// etichete cu halou, în ordinea populației; sar peste cele care se suprapun cu alte etichete sau cu un pin
function mapCityLabels(c, css, W, H, px, py) {
  if (!MAP.cities || MAP.z < 2.5) return;
  const ink = mapTone(css, '--map-ink'), halo = mapTone(css, '--map-sea-2'), placed = MAP.hits.map(h => [h.x - h.r, h.y - h.r, h.x + h.r, h.y + h.r]), maxPop = MAP.cities[0] ? MAP.cities[0][4] : 1;
  c.save(); c.textAlign = 'left'; c.textBaseline = 'middle'; c.lineJoin = 'round'; let shown = 0;
  for (const [name, , lat, lon, pop] of MAP.cities) {
    const x = px(mapX(lon)), y = py(mapY(lat)); if (x < 4 || y < 4 || x > W - 4 || y > H - 4) continue;
    const big = pop >= maxPop * 0.2, size = big ? 13 : 11; c.font = `${big ? 600 : 500} ${size}px system-ui, sans-serif`;
    const w = c.measureText(name).width, box = [x + 5, y - size / 2 - 1, x + 9 + w, y + size / 2 + 1];
    if (placed.some(p => box[0] < p[2] && box[2] > p[0] && box[1] < p[3] && box[3] > p[1])) continue;
    placed.push(box); c.fillStyle = ink; c.globalAlpha = .9; c.beginPath(); c.arc(x, y, 2, 0, 6.2832); c.fill();
    c.lineWidth = 3; c.strokeStyle = halo; c.globalAlpha = .75; c.strokeText(name, x + 7, y); c.globalAlpha = 1; c.fillStyle = ink; c.fillText(name, x + 7, y);
    if (++shown >= 120) break;
  }
  c.restore();
}
// râuri (Natural Earth 50m): [min_zoom, [[lon,lat],…]]; cele mici apar abia la zoom mai mare, grosimea crește cu zoomul
function mapRivers(c, css, px, py) {
  if (!MAP.rp || !MAP.rp.length) return;
  const vis = new Path2D(), thin = new Path2D();
  MAP.rp.forEach(([mz, r]) => {
    if (MAP.z < mz - 1.5 || !mapInView(r)) return; const p = mz <= 3 ? vis : thin;
    for (let i = 0, a = r.a; i < a.length; i += 2) { const x = px(a[i]), y = py(a[i + 1]); i ? p.lineTo(x, y) : p.moveTo(x, y); }
  });
  c.save(); c.lineJoin = c.lineCap = 'round'; c.strokeStyle = mapTone(css, '--map-river');
  c.lineWidth = Math.min(2.6, 0.9 + MAP.z * 0.18); c.stroke(vis); c.lineWidth = Math.min(1.6, 0.6 + MAP.z * 0.12); c.globalAlpha = .8; c.stroke(thin); c.restore();
}
function mapDraw() {
  MAP.raf = 0; if (S.view !== 'map' || !MAP.cv) return;
  const [W, H] = mapSize(), c = MAP.ctx, sc = mapScale(), css = getComputedStyle(document.documentElement);
  const px = x => (x - MAP.cx) * sc + W / 2, py = y => (y - MAP.cy) * sc + H / 2;
  MAP.view = [MAP.cx - W / 2 / sc, MAP.cx + W / 2 / sc, MAP.cy - H / 2 / sc, MAP.cy + H / 2 / sc];   // zona vizibilă în coordonate Mercator
  const fast = !!(MAP.drag && MAP.drag.moved) || MAP.zooming;          // în timpul gestului: fără umbre și textură
  c.clearRect(0, 0, W, H);
  const sea = c.createRadialGradient(W / 2, H / 2, 0, W / 2, H / 2, Math.hypot(W, H) / 2); sea.addColorStop(0, mapTone(css, '--map-sea-1')); sea.addColorStop(1, mapTone(css, '--map-sea-2'));
  c.fillStyle = sea; c.fillRect(0, 0, W, H);
  mapGraticule(c, css, W, H, px, py, sc);
  const land = new Path2D();
  MAP.wp.forEach(r => { if (!mapInView(r)) return; for (let i = 0, a = r.a; i < a.length; i += 2) { const x = px(a[i]), y = py(a[i + 1]); i ? land.lineTo(x, y) : land.moveTo(x, y); } land.closePath(); });
  if (!fast) { c.save(); c.shadowColor = mapTone(css, '--map-glow'); c.shadowBlur = 16; c.fillStyle = mapTone(css, '--map-land-2'); c.fill(land); c.restore(); }   // aureolă de coastă
  const lg = c.createLinearGradient(0, 0, 0, H); lg.addColorStop(0, mapTone(css, '--map-land-1')); lg.addColorStop(1, mapTone(css, '--map-land-2'));
  c.fillStyle = lg; c.fill(land);
  if (!fast) { c.save(); c.globalAlpha = .1; c.fillStyle = mapTexture(c, mapTone(css, '--map-ink')); c.fill(land); c.restore(); }
  c.lineJoin = 'round'; c.lineWidth = 1; c.strokeStyle = mapTone(css, '--map-coast'); c.stroke(land);
  mapRivers(c, css, px, py);
  // grupare pe grilă de 36 px; poziția grupului = media ponderată a punctelor lui
  const cell = 36, g = new Map();
  MAP.pp.forEach(({ p, x: nx, y: ny }) => {
    const x = px(nx), y = py(ny); if (x < -cell || y < -cell || x > W + cell || y > H + cell) return;
    const k = Math.floor(x / cell) + ',' + Math.floor(y / cell), o = g.get(k) || { n: 0, best: 0, x, y, lat: p[0], lon: p[1] };
    o.n += p[2]; if (p[2] > o.best) { o.best = p[2]; o.x = x; o.y = y; o.lat = p[0]; o.lon = p[1]; } g.set(k, o);   // cercul stă pe cea mai numeroasă celulă reală (media ar putea cădea în mare)
  });
  MAP.hits = []; const ring = mapTone(css, '--map-ring'), p1 = mapTone(css, '--map-pin1'), p2 = mapTone(css, '--map-pin2');
  c.font = '600 11px system-ui, sans-serif'; c.textAlign = 'center'; c.textBaseline = 'middle';
  g.forEach(o => {
    const x = o.x, y = o.y, r = Math.min(22, 5 + Math.sqrt(o.n) * 1.4);
    c.save(); if (!fast) { c.shadowColor = 'rgba(0,0,0,.4)'; c.shadowBlur = 6; c.shadowOffsetY = 2; }
    c.fillStyle = ring; c.beginPath(); c.arc(x, y, r + 2, 0, 6.2832); c.fill(); c.restore();            // inel crem = „pin” de hartă
    const pin = c.createRadialGradient(x - r / 3, y - r / 3, 0, x, y, r); pin.addColorStop(0, p1); pin.addColorStop(1, p2);
    c.fillStyle = pin; c.beginPath(); c.arc(x, y, r, 0, 6.2832); c.fill();
    if (r > 9) { c.fillStyle = '#fff'; c.fillText(o.n > 999 ? Math.round(o.n / 100) / 10 + 'k' : String(o.n), x, y); }
    MAP.hits.push({ x, y, r: r + 3, lat: o.lat, lon: o.lon, n: o.n });
  });
  mapCityLabels(c, css, W, H, px, py); if (!fast) mapCitiesLoad();
  mapCompass(c, css, W, H);
  c.strokeStyle = mapTone(css, '--map-ink'); c.globalAlpha = .4; c.lineWidth = 1; c.strokeRect(5.5, 5.5, W - 11, H - 11); c.globalAlpha = .2; c.strokeRect(2.5, 2.5, W - 5, H - 5); c.globalAlpha = 1;
}
const mapLater = () => { if (!MAP.raf) MAP.raf = requestAnimationFrame(mapDraw); };
function mapBind(cv) {
  cv.tabIndex = 0; cv.setAttribute('role', 'application'); cv.setAttribute('aria-label', 'Hartă: săgeți pentru deplasare, + și − pentru mărire');
  cv.addEventListener('keydown', e => {   // tastatura: deplasare cu săgeți (80 px), mărire cu + / −
    const st = 80 / mapScale();
    if (e.key === 'ArrowLeft') MAP.cx -= st; else if (e.key === 'ArrowRight') MAP.cx += st; else if (e.key === 'ArrowUp') MAP.cy -= st; else if (e.key === 'ArrowDown') MAP.cy += st;
    else if (e.key === '+' || e.key === '=') MAP.z = Math.min(14, MAP.z + .5); else if (e.key === '-' || e.key === '_') MAP.z = Math.max(0, MAP.z - .5); else return;
    e.preventDefault(); mapLater();
  });
  cv.addEventListener('wheel', e => {
    e.preventDefault(); const r = cv.getBoundingClientRect(), sc = mapScale(), mx = (e.clientX - r.left - r.width / 2) / sc + MAP.cx, my = (e.clientY - r.top - r.height / 2) / sc + MAP.cy;
    MAP.z = Math.max(0, Math.min(14, MAP.z - e.deltaY * 0.0015)); const s2 = mapScale();
    MAP.cx = mx - (e.clientX - r.left - r.width / 2) / s2; MAP.cy = my - (e.clientY - r.top - r.height / 2) / s2; mapLater();
    MAP.zooming = true; clearTimeout(MAP.zt); MAP.zt = setTimeout(() => { MAP.zooming = false; mapLater(); }, 160);
  }, { passive: false });
  cv.addEventListener('pointerdown', e => { MAP.drag = { x: e.clientX, y: e.clientY, moved: false }; cv.setPointerCapture(e.pointerId); });
  cv.addEventListener('pointermove', e => {
    const d = MAP.drag; if (!d) return; const dx = e.clientX - d.x, dy = e.clientY - d.y; if (Math.abs(dx) + Math.abs(dy) > 3) d.moved = true;
    if (d.moved) { const sc = mapScale(); MAP.cx -= dx / sc; MAP.cy -= dy / sc; d.x = e.clientX; d.y = e.clientY; mapLater(); }
  });
  cv.addEventListener('pointerup', e => {
    const d = MAP.drag; MAP.drag = null; if (d && d.moved) mapLater(); if (!d || d.moved) return;
    const r = cv.getBoundingClientRect(), x = e.clientX - r.left, y = e.clientY - r.top;
    const h = MAP.hits.filter(q => Math.hypot(q.x - x, q.y - y) <= q.r).sort((a, b) => Math.hypot(a.x - x, a.y - y) - Math.hypot(b.x - x, b.y - y))[0];
    if (!h) return;
    const km = 40075 / mapScale() * 54 * Math.cos(h.lat * Math.PI / 180), radius = Math.max(1, Math.min(500, Math.round(km)));   // raza ~ mărimea celulei de pe ecran
    setGeo(+h.lat.toFixed(4), +h.lon.toFixed(4), radius, tr('Pe hartă'), true);
  });
}
new ResizeObserver(() => { if (S.view === 'map' && MAP.cv) mapLater(); }).observe($('#mapView'));
