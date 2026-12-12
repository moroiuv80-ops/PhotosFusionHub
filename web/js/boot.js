// ---------- accesibilitate ----------
// Carduri: focusabile și deschise cu Enter / Spațiu (conțin un buton — inimioara — deci nu primesc role=button).
// Enter deschide cardul; Space la fel, sau, dacă `onSpace` e dat (galerie), bifează/debifează selecția.
function kbCard(c, label, onSpace) {
  c.tabIndex = 0; c.setAttribute('role', 'group'); c.setAttribute('aria-label', label);
  c.addEventListener('keydown', e => {
    if (e.target !== c || (e.key !== 'Enter' && e.key !== ' ')) return;
    e.preventDefault();
    if (e.key === ' ' && onSpace) onSpace(e); else c.click();
  });
}
// Nume pentru câmpuri / butoane fără text (etichete în română, aplicate la pornire).
const ARIA = { q: 'Caută în bibliotecă', btnClr: 'Șterge căutarea', btnHelp: 'Scurtături de tastatură',
  newTag: 'Adaugă etichetă', btnNav: 'Bara de navigare',
  newPill: 'Arată pozele noi', emptyBtn: 'Acțiune', lbPrev: 'Poza precedentă', lbNext: 'Poza următoare', ssSlider: 'Durata unei poze în prezentare',
  dashClose: 'Închide', impClose: 'Închide', lbClose: 'Închide', albPickClose: 'Închide', dupClose: 'Închide', cmpClose: 'Închide', helpClose: 'Închide',
  benchN: 'Număr de poze pentru test', setDays: 'Zile de păstrare în coș', setSched: 'Ora scanării zilnice', setEmbFrom: 'Începutul ferestrei de noapte pentru indexare', setEmbUntil: 'Sfârșitul ferestrei de noapte pentru indexare',
  albPickNew: 'Numele albumului nou' };   // câmpurile cu etichetă vizibilă (<label for> sau <label> care le învelește) nu apar aici: un aria-label diferit ar acoperi eticheta
function labelControls(root) {
  (root || document).querySelectorAll('button, a.btn, .iconbtn').forEach(b => {
    if (b.hasAttribute('aria-label')) return; const txt = b.textContent.trim();
    if ((!txt || /^[×✕✖xX+\-]$/.test(txt)) && b.title) b.setAttribute('aria-label', b.title);
  });
  (root || document).querySelectorAll('input, select, textarea').forEach(i => {
    if (i.type === 'hidden' || i.type === 'file' || i.hasAttribute('aria-label') || (i.labels && i.labels.length)) return;
    const n = i.title || i.placeholder; if (n) i.setAttribute('aria-label', n);
  });
}
Object.entries(ARIA).forEach(([id, l]) => { const e = document.getElementById(id); if (e && !e.hasAttribute('aria-label')) e.setAttribute('aria-label', l); });
labelControls();
(function () {                                    // butoanele create dinamic (carduri, chip-uri, etichete) primesc nume la fel
  let pending = new Set(), queued = false;
  new MutationObserver(ms => {
    ms.forEach(m => m.addedNodes.forEach(n => { if (n.nodeType === 1) pending.add(n); }));
    if (queued || !pending.size) return; queued = true;
    requestAnimationFrame(() => { const nodes = [...pending]; pending = new Set(); queued = false; nodes.forEach(n => { if (n.matches && n.matches('button, a.btn, .iconbtn')) labelControls(n.parentNode); labelControls(n); }); });
  }).observe(document.body, { childList: true, subtree: true });
})();
// Ferestre: rol de dialog, focus în fereastră la deschidere și înapoi la închidere (un singur observator pe clasa „open”).
(function () {
  const NAMES = { lb: 'Vizualizare fișier', cmp: 'Comparare', dash: 'Panou', imp: 'Import', dup: 'Duplicate', help: 'Scurtături de tastatură', albPick: 'Adaugă la album' };
  document.querySelectorAll('.overlay').forEach(ov => {
    const modal = ov.querySelector('.modal'); if (!modal) return;
    const hd = modal.querySelector('.mh b, h3'), name = (hd && hd.textContent.trim()) || NAMES[ov.id] || ov.id;
    modal.setAttribute('role', 'dialog'); modal.setAttribute('aria-modal', 'true'); modal.setAttribute('aria-label', NAMES[ov.id] || name); modal.tabIndex = -1;
    let back = null, was = ov.classList.contains('open');
    // capcană de focus: Tab / Shift+Tab rămân în fereastră
    modal.addEventListener('keydown', e => {
      if (e.key !== 'Tab') return;
      const f = [...modal.querySelectorAll('a[href], button, input, select, textarea, [tabindex]')].filter(x => x.tabIndex >= 0 && !x.disabled && x.offsetParent !== null);
      if (!f.length) { e.preventDefault(); modal.focus(); return; }
      const first = f[0], last = f[f.length - 1], cur = document.activeElement;
      if (e.shiftKey && (cur === first || cur === modal)) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && cur === last) { e.preventDefault(); first.focus(); }
    });
    new MutationObserver(() => {
      const open = ov.classList.contains('open');
      if (open && !was) { back = document.activeElement; modal.focus({ preventScroll: true }); }
      else if (!open && was && back && document.contains(back)) { try { back.focus({ preventScroll: true }); } catch (e) {} back = null; }
      was = open;
    }).observe(ov, { attributes: true, attributeFilter: ['class'] });
  });
})();

// aria-pressed al butoanelor-comutator urmărește clasa „on” / „pri”: starea se schimbă într-un singur loc (classList), iar atributul se potrivește singur.
(function () {
  const on = e => e.classList.contains('on') || e.classList.contains('pri');
  const sync = e => { if (e.hasAttribute('aria-pressed')) e.setAttribute('aria-pressed', String(on(e))); };
  document.querySelectorAll('#themeSeg button, #langSeg button, #dupTabExact, #dupTabNear, #zInfo, #cmpSync, #cmpInfo, #btnSel, #lbFav').forEach(b => b.setAttribute('aria-pressed', 'false'));
  document.querySelectorAll('[aria-pressed]').forEach(sync);
  new MutationObserver(ms => ms.forEach(m => sync(m.target))).observe(document.body, { subtree: true, attributes: true, attributeFilter: ['class'] });
})();

// ---------- pornire ----------
if (matchMedia('(pointer:fine)').matches) $('#q').focus();   // pe telefon nu: ar deschide tastatura și sugestiile la fiecare încărcare
$('#sort').value = 'similarity'; initShell(); loadColl(); loadSaved(); loadGallery(true); refreshStatus(); refreshImport(); loadPeople(); BOOTED = true;

// ---------- service worker (doar pe localhost / HTTPS; în rest browserul îl refuză și aplicația merge normal) ----------
if ('serviceWorker' in navigator) {
  // o versiune nouă a service worker-ului așteaptă acceptul tău (sw.js nu mai face skipWaiting singur): toast cu „Reîncarcă”
  const had = !!navigator.serviceWorker.controller;
  const offer = w => toastAction('Versiune nouă disponibilă', 'Reîncarcă', () => w.postMessage('skip'), 60000);
  navigator.serviceWorker.register('/sw.js').then(reg => {
    if (reg.waiting && had) offer(reg.waiting);
    reg.addEventListener('updatefound', () => { const w = reg.installing; w && w.addEventListener('statechange', () => { if (w.state === 'installed' && had) offer(w); }); });
  }).catch(() => {});
  let reloading = false;   // prima instalare (clients.claim) nu reîncarcă pagina
  navigator.serviceWorker.addEventListener('controllerchange', () => { if (had && !reloading) { reloading = true; location.reload(); } });
}

