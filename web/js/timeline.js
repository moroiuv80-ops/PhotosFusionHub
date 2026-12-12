// ---------- cronologie: bară verticală discretă (apare doar la sortarea după dată) ----------
// Pozițiile sunt proporționale cu NUMĂRUL de poze (nu cu timpul), deci anii fără poze nu fac goluri. În modul galerie lunile vin de la server
// (`/api/timeline`, cu aceleași filtre ca lista); în modul căutare se deduc din rezultatele deja încărcate. Un clic/o tragere pe bară sau
// tastele ←/↑/↓/Home/End derulează în biblioteca întreagă (pozele de deasupra rămân accesibile).
const TL = { months: [], total: 0, seq: 0, want: false, drag: false, busy: false, raf: 0, cur: 0 };
const tlBar = el('div'); tlBar.id = 'tlBar'; tlBar.hidden = true;
tlBar.tabIndex = 0; tlBar.setAttribute('role', 'slider'); tlBar.setAttribute('aria-orientation', 'vertical'); tlBar.setAttribute('aria-label', 'Cronologie');
const tlTrack = el('div', 'tl-track'), tlTicks = el('div', 'tl-ticks'), tlThumb = el('div', 'tl-thumb'), tlTip = el('div', 'tl-tip');
tlBar.append(tlTrack, tlTicks, tlThumb, tlTip); document.body.append(tlBar);

const tlLabel = m => !m ? '' : m.undated ? tr('Fără dată') : new Date(m.y, m.m - 1, 1).toLocaleDateString(LOCALE, { month: 'short', year: 'numeric' });
// luna care conține poza cu indicele `i` (căutare binară după `start`)
function tlMonthAt(i) {
  const ms = TL.months; if (!ms.length) return null;
  let lo = 0, hi = ms.length - 1; while (lo < hi) { const mid = (lo + hi + 1) >> 1; ms[mid].start <= i ? lo = mid : hi = mid - 1; }
  return ms[lo];
}
const gbase = () => S.mode === 'gallery' ? S.base : 0;   // indicele global al primului item încărcat
const tlFrac = i => TL.total > 1 ? Math.min(1, Math.max(0, i / (TL.total - 1))) : 0;
const tlIndex = f => Math.round(Math.min(1, Math.max(0, f)) * Math.max(0, TL.total - 1));

// lunile în ordinea listei, cu indicele primei poze din fiecare. Pozele fără dată (înainte de 1990 sau fără EXIF) stau la sfârșit la
// sortarea descendentă și la început la cea ascendentă, exact ca în SQL (`taken` NULL / mic = cel mai mic).
function tlFromServer(r, desc) {
  const ms = []; r.years.forEach(y => y.months.forEach(m => ms.push({ y: +y.year, m: +m.month, count: m.count })));   // server: ym descrescător
  if (!desc) ms.reverse();
  const und = r.undated ? [{ undated: true, count: r.undated }] : [];
  const all = desc ? [...ms, ...und] : [...und, ...ms]; let at = 0;
  all.forEach(m => { m.start = at; at += m.count; }); return all;
}
function tlFromItems(items) {
  const ms = []; items.forEach((it, i) => {
    const d = it.taken >= 631152000 ? new Date(it.taken * 1000) : null, y = d && d.getFullYear(), m = d && d.getMonth() + 1, last = ms[ms.length - 1];
    if (last && (d ? !last.undated && last.y === y && last.m === m : last.undated)) last.count++;
    else ms.push(d ? { y, m, count: 1, start: i } : { undated: true, count: 1, start: i });
  }); return ms;
}

function tlPaint() {
  tlTicks.replaceChildren(); const H = tlBar.clientHeight; if (!TL.months.length || !H) return;
  let lastY = -99, lastYear = null;
  TL.months.forEach(m => {
    const year = m.undated ? 'x' : m.y; if (year === lastYear) return; lastYear = year;      // câte o gradație pe an (prima lună întâlnită)
    const y = tlFrac(m.start) * H, t = el('span', 'tl-tick'); t.style.top = y + 'px';
    if (y - lastY >= 18) { t.dataset.lbl = m.undated ? '·' : String(m.y); lastY = y; }
    tlTicks.append(t);
  });
  tlMove();
}
function tlMove(f) {
  const H = tlBar.clientHeight, fr = f === undefined ? tlFrac(TL.cur) : f; tlThumb.style.top = Math.max(0, Math.min(H - 22, fr * H - 11)) + 'px';
  const m = tlMonthAt(tlIndex(fr)), lbl = tlLabel(m); tlBar.setAttribute('aria-valuetext', lbl); if (!TL.busy) tlTip.textContent = lbl;
}
// indicele primei poze vizibile: rândul care conține marginea de sus a ferestrei
function tlCurrent() {
  const rows = L.rows; if (!rows.length) return 0;
  const y = window.scrollY - (grid.getBoundingClientRect().top + window.scrollY) + 8; let lo = 0, hi = rows.length - 1;
  while (lo < hi) { const m = (lo + hi) >> 1; rows[m].top + rows[m].h < y ? lo = m + 1 : hi = m; }
  return gbase() + rows[lo].from;
}
window.addEventListener('scroll', () => { if (tlBar.hidden || TL.drag || TL.raf) return; TL.raf = requestAnimationFrame(() => { TL.raf = 0; TL.cur = tlCurrent(); tlMove(); }); }, { passive: true });

// vizibilitatea și datele: se apelează după încărcarea primei pagini, după o căutare și la schimbarea vizualizării
async function tlSync() {
  const sort = $('#sort').value, want = S.view === 'library' && (sort === 'date-desc' || sort === 'date-asc');
  const seq = ++TL.seq; TL.want = want;
  const total = S.mode === 'search' ? S.items.length : (S.total || 0);
  if (!want || !total) { tlBar.hidden = true; document.body.classList.remove('hasTl'); return; }
  try {
    const months = S.mode === 'search' ? tlFromItems(S.items) : tlFromServer(await api('/api/timeline?' + filtParams(new URLSearchParams())), sort === 'date-desc');
    if (seq !== TL.seq) return;
    TL.months = months; TL.total = months.reduce((a, m) => a + m.count, 0) || total;       // la neconcordanță, pozițiile se raportează la suma lunilor
  } catch (e) { if (seq === TL.seq) { tlBar.hidden = true; document.body.classList.remove('hasTl'); } return; }
  tlBar.hidden = false; document.body.classList.add('hasTl'); tlSbw(); TL.cur = tlCurrent(); tlPaint();
}
// rezervă din start locul barei: padding-ul de 50 px adăugat abia după primul paint reașază toată grila; tlSync îl scoate dacă bara nu apare
function tlReserve() { const s = $('#sort').value; if (S.view === 'library' && (s === 'date-desc' || s === 'date-asc')) document.body.classList.add('hasTl'); }
const tlSbw = () => document.documentElement.style.setProperty('--sbw', Math.max(0, window.innerWidth - document.documentElement.clientWidth) + 'px');
window.addEventListener('resize', () => { tlSbw(); tlPaint(); });
new ResizeObserver(() => { if (!tlBar.hidden) tlPaint(); }).observe(tlBar);

// saltul: în modul galerie încarcă paginile până la țintă, apoi derulează la rândul ei
async function tlJump(idx) {
  if (TL.busy || !TL.months.length) return; idx = Math.max(0, Math.min(idx, TL.total - 1));
  TL.busy = true; tlBar.setAttribute('aria-busy', 'true'); tlBar.classList.add('busy'); tlTip.textContent = tr('Se încarcă…');
  try {
    if (S.mode === 'gallery') {
      const end = S.base + S.items.length;
      if (idx < S.base || idx - end >= 400) await loadAt(idx); else if (idx >= end) await loadUntil(idx);   // aproape: continuă lista; departe: repornește ancorat
    }
    const rows = L.rows; if (!rows.length) return; const li = idx - gbase();
    let lo = 0, hi = rows.length - 1; while (lo < hi) { const mid = (lo + hi) >> 1; rows[mid].to <= li ? lo = mid + 1 : hi = mid; }
    window.scrollTo({ top: grid.getBoundingClientRect().top + window.scrollY + rows[lo].top - 8, behavior: 'auto' });
    TL.cur = gbase() + rows[lo].from;
  } catch (e) { toast(e.message, 5000); }
  finally { TL.busy = false; tlBar.removeAttribute('aria-busy'); tlBar.classList.remove('busy'); tlMove(); }
}

// ---------- interacțiune ----------
const tlFracAt = e => { const r = tlBar.getBoundingClientRect(); return (e.clientY - r.top) / Math.max(1, r.height); };
function tlHover(e) { if (tlBar.hidden || TL.busy) return; const f = tlFracAt(e), m = tlMonthAt(tlIndex(f)); tlTip.textContent = tlLabel(m); tlTip.style.top = Math.max(0, Math.min(tlBar.clientHeight - 24, f * tlBar.clientHeight - 12)) + 'px'; }
tlBar.addEventListener('pointermove', e => { tlHover(e); if (TL.drag) tlMove(Math.min(1, Math.max(0, tlFracAt(e)))); });
tlBar.addEventListener('pointerdown', e => {
  if (TL.busy) return; TL.drag = true; tlBar.classList.add('drag'); try { tlBar.setPointerCapture(e.pointerId); } catch (err) {}
  tlHover(e); tlMove(Math.min(1, Math.max(0, tlFracAt(e)))); e.preventDefault();
});
const tlEnd = e => {
  if (!TL.drag) return; TL.drag = false; tlBar.classList.remove('drag');
  if (e.type === 'pointerup') tlJump(tlIndex(tlFracAt(e)));
};
tlBar.addEventListener('pointerup', tlEnd); tlBar.addEventListener('pointercancel', tlEnd);
tlBar.addEventListener('keydown', e => {
  const ms = TL.months; if (!ms.length || TL.busy) return;
  const cur = tlMonthAt(TL.cur), i = ms.indexOf(cur), go = k => { e.preventDefault(); const t = ms[Math.max(0, Math.min(ms.length - 1, k))]; tlJump(t.start); };
  if (e.key === 'ArrowDown') go(i + 1); else if (e.key === 'ArrowUp') go(i - 1);
  else if (e.key === 'PageDown') go(i + 12); else if (e.key === 'PageUp') go(i - 12);
  else if (e.key === 'Home') go(0); else if (e.key === 'End') go(ms.length - 1);
});
