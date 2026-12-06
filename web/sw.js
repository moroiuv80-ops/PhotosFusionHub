// Service worker minimal: doar „coaja” aplicației (pagina, css, js, iconițe) rămâne disponibilă când serverul local e oprit.
// Doar „/” și /static/* se păstrează: pozele, miniaturile și răspunsurile /api/* nu ajung în cache-ul browserului.
const CACHE = 'pfh-shell-v1';

self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', e => e.waitUntil(
  caches.keys().then(ks => Promise.all(ks.filter(k => k !== CACHE).map(k => caches.delete(k)))).then(() => self.clients.claim())
));

self.addEventListener('fetch', e => {
  const u = new URL(e.request.url);
  if (e.request.method !== 'GET' || u.origin !== location.origin) return;
  if (u.pathname !== '/' && !u.pathname.startsWith('/static/')) return;
  // întâi rețeaua (după o actualizare apare imediat codul nou), cache doar dacă serverul nu răspunde
  e.respondWith(
    fetch(e.request).then(r => {
      if (r.ok && !r.redirected) { const c = r.clone(); caches.open(CACHE).then(ca => ca.put(e.request, c)); }
      return r;
    }).catch(() => caches.match(e.request).then(r => r || Response.error()))
  );
});
