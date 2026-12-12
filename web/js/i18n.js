// ---------- limbă (ro / en) ----------
// Româna e textul-sursă din HTML și JS. Pentru „en”, un observator înlocuiește textele (noduri de text și atribute title / placeholder /
// aria-label / alt) după dicționarul din i18n-en.js, inclusiv pentru conținutul creat mai târziu de scripturi. Pentru „ro” nu face nimic.
// shortcut: un text fără intrare în dicționar rămâne în română; de completat în i18n-en.js când apare unul nou.
const LANG = document.documentElement.lang === 'en' ? 'en' : 'ro';   // decis de scriptul din <head> din index.html (care încarcă și i18n-en.js)
const LOCALE = LANG === 'ro' ? 'ro-RO' : 'en-GB';
document.documentElement.lang = LANG;

const tr = (() => {
  if (LANG === 'ro') return s => s;
  const norm = s => s.replace(/[”"]/g, '"');
  // formele românești de plural („20 de poze”, „1 poză”) se aduc la forma din dicționar („20 poze”); la ieșire „1 photos” devine „1 photo”
  const SING = { poză: 'poze', fișier: 'fișiere', eveniment: 'evenimente' };
  const plural = s => s.replace(/(\d) de (?=\p{L})/gu, '$1 ').replace(/(^|[^\d.,])1 (poză|fișier|eveniment)(?!\p{L})/gu, (_, a, w) => a + '1 ' + SING[w]);
  const one = s => s.replace(/(^|[^\d.,])1 (photos|files|events)\b/g, (_, a, w) => a + '1 ' + w.slice(0, -1));
  const exact = new Map(), pats = [];
  for (const [k, v] of Object.entries(I18N_EN)) {
    if (!k.includes('{}')) { exact.set(norm(k), v); continue; }
    const parts = norm(k).split('{}');
    const lit = parts.reduce((a, b) => (b.length > a.length ? b : a), '');
    const re = new RegExp('^' + parts.map(p => p.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('(.+?)') + '$', 's');
    pats.push({ lit, re, out: v, n: parts.join('').length });
  }
  pats.sort((a, b) => b.n - a.n);                 // tiparele mai specifice întâi
  const cache = new Map();
  return s => {
    if (typeof s !== 'string' || !s.trim()) return s;
    const lead = s.match(/^\s*/)[0], tail = s.match(/\s*$/)[0], core = s.trim();
    let r = cache.get(core);
    if (r === undefined) {
      const k = plural(norm(core));
      r = exact.get(k) ?? null;
      if (r === null) for (const p of pats) {
        if (!k.includes(p.lit)) continue;
        const m = p.re.exec(k);
        if (m) { r = p.out.replace(/\{(\d)\}/g, (_, i) => m[+i] ?? ''); break; }
      }
      if (r !== null) r = one(r);
      if (cache.size > 5000) cache.clear();
      cache.set(core, r);
    }
    return r === null ? s : lead + r + tail;
  };
})();

if (LANG !== 'ro') {
  const ATTRS = ['title', 'placeholder', 'aria-label', 'alt'];
  const fixNode = n => {
    if (n.nodeType === 3) {
      const p = n.parentNode && n.parentNode.nodeName;
      if (p === 'SCRIPT' || p === 'STYLE') return;
      const t = tr(n.nodeValue); if (t !== n.nodeValue) n.nodeValue = t;
    } else if (n.nodeType === 1) {
      if (n.nodeName === 'SCRIPT' || n.nodeName === 'STYLE') return;
      for (const a of ATTRS) if (n.hasAttribute(a)) { const v = n.getAttribute(a), t = tr(v); if (t !== v) n.setAttribute(a, t); }
      n.childNodes.forEach(fixNode);
    }
  };
  const start = () => {
    document.title = tr(document.title);
    fixNode(document.body);
    new MutationObserver(ms => ms.forEach(m => {
      if (m.type === 'childList') m.addedNodes.forEach(fixNode);
      else if (m.type === 'characterData') fixNode(m.target);
      else if (m.type === 'attributes') fixNode(m.target.nodeType === 1 ? m.target : m.target.parentNode);
    })).observe(document.body, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ATTRS });
  };
  if (document.body) start(); else document.addEventListener('DOMContentLoaded', start);
}

function setLang(l) { try { localStorage.setItem('lang', l); } catch (e) {} location.reload(); }
