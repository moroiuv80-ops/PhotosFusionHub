// Service worker minimal. Aplicația nu poate lucra fără server (tot conținutul vine din /api), deci când serverul e oprit
// nu se arată „coaja” goală, ci /static/offline.html, care spune ce se întâmplă. Pozele și /api/* nu ajung în cache-ul browserului.
const CACHE = 'pfh-shell-v3', OFFLINE = '/static/offline.html';

self.addEventListener('install', e => e.waitUntil(caches.open(CACHE).then(c => c.add(OFFLINE))));
// o versiune nouă așteaptă până o acceptă utilizatorul: butonul „Reîncarcă” din pagină trimite 'skip' (prima instalare nu are ce aștepta)
self.addEventListener('message', e => { if (e.data === 'skip') self.skipWaiting(); });
self.addEventListener('activate', e => e.waitUntil(
  caches.keys().then(ks => Promise.all(ks.filter(k => k !== CACHE).map(k => caches.delete(k)))).then(() => self.clients.claim())
));

self.addEventListener('fetch', e => {
  const u = new URL(e.request.url);
  if (e.request.method !== 'GET' || u.origin !== location.origin) return;
  if (e.request.mode === 'navigate') { e.respondWith(fetch(e.request).catch(() => caches.match(OFFLINE))); return; }
  if (!u.pathname.startsWith('/static/')) return;
  // întâi rețeaua (după o actualizare apare imediat codul nou), cache doar dacă serverul nu răspunde
  e.respondWith(
    fetch(e.request).then(r => {
      if (r.ok && !r.redirected) {
        const c = r.clone();
        caches.open(CACHE).then(async ca => { for (const k of await ca.keys()) if (new URL(k.url).pathname === u.pathname && k.url !== e.request.url) await ca.delete(k); return ca.put(e.request, c); });   // un build nou (?v=) nu lasă copii vechi
      }
      return r;
    }).catch(() => caches.match(e.request).then(r => r || Response.error()))
  );
});
