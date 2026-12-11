// ---------- profil (blocul din josul panoului de navigare + fereastra de profil) ----------
const ROLE_LABEL = { admin: 'administrator', editor: 'editor', viewer: 'doar citire' };
let ME = null;
const initials = m => {
  const n = ((m.first_name || '') + ' ' + (m.last_name || '')).trim() || m.username || '';
  const p = n.split(/\s+/).filter(Boolean);
  return (p.length > 1 ? p[0][0] + p[p.length - 1][0] : (p[0] || '?').slice(0, 2)).toUpperCase();
};
const shownName = m => ((m.first_name || '') + ' ' + (m.last_name || '')).trim() || m.username || (m.local ? 'Administrator local' : 'Cont comun');

function paintProfile() {
  const m = ME; if (!m) return;
  $('#navUser').hidden = false;
  $('#navAvatar').textContent = $('#profAvatar').textContent = m.local ? '⌂' : initials(m);
  $('#navName').textContent = $('#profTitle').textContent = shownName(m);
  const role = ROLE_LABEL[m.role] || m.role;
  $('#navRole').textContent = $('#profSub').textContent = m.local ? 'calculatorul gazdă' : role;
  $('#navLogout').hidden = $('#profLogout').hidden = !m.remote;
  const personal = !!m.username;                                   // cont personal: nume + parolă editabile
  $('#profForm').hidden = $('#pwForm').hidden = !personal;
  $('#profLocal').hidden = personal || !m.local;
  if (personal) { $('#profUser').value = $('#pwUser').value = m.username; $('#profFirst').value = m.first_name || ''; $('#profLast').value = m.last_name || ''; }
}

function paintTheme() { document.querySelectorAll('#themeSeg [data-t]').forEach(b => b.classList.toggle('pri', b.dataset.t === themeChoice())); document.querySelectorAll('#langSeg [data-l]').forEach(b => b.classList.toggle('pri', b.dataset.l === LANG)); }
// Preferințele contului (limba, tema) se salvează pe server, ca să te urmărească pe orice dispozitiv; gazda și parola comună rămân pe localStorage.
async function savePref(p) { if (!ME || !ME.username) return; try { await api('/api/me/prefs', { method: 'PATCH', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(p) }); } catch (e) { toast(e.message); } }
function openProf() { paintProfile(); paintTheme(); $('#prof').classList.add('open'); $('#prof .modal').focus(); }
function closeProf() { $('#prof').classList.remove('open'); }
async function doLogout() {
  try { await api('/api/logout', { method: 'POST' }); } catch (e) {}
  location.replace('/login');
}

$('#navUserBtn').onclick = openProf; $('#profClose').onclick = closeProf;
$('#prof').addEventListener('click', e => { if (e.target.id === 'prof') closeProf(); });
$('#navLogout').onclick = $('#profLogout').onclick = doLogout;
document.querySelectorAll('#themeSeg [data-t]').forEach(b => b.onclick = () => { chooseTheme(b.dataset.t); paintTheme(); savePref({ theme: b.dataset.t }); });
document.querySelectorAll('#langSeg [data-l]').forEach(b => b.onclick = async () => { if (b.dataset.l === LANG) return; await savePref({ lang: b.dataset.l }); setLang(b.dataset.l); });

$('#profForm').onsubmit = async e => {
  e.preventDefault();
  try {
    const r = await api('/api/me', { method: 'PATCH', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ first_name: $('#profFirst').value, last_name: $('#profLast').value }) });
    ME.first_name = r.first_name; ME.last_name = r.last_name; paintProfile(); toast('Profil salvat', 2000);
  } catch (err) { toast(err.message); }
};
$('#pwForm').onsubmit = async e => {
  e.preventDefault(); ['#pwCur', '#pwNew', '#pwNew2'].forEach(i => fieldError($(i)));
  if ($('#pwNew').value !== $('#pwNew2').value) { fieldError($('#pwNew2'), 'Parolele noi nu coincid'); return; }
  try {
    await api('/api/me/password', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ current: $('#pwCur').value, new: $('#pwNew').value }) });
    $('#pwCur').value = $('#pwNew').value = $('#pwNew2').value = ''; toast('Parola a fost schimbată', 3000);
  } catch (err) { fieldError($([403, 429].includes(err.status) ? '#pwCur' : '#pwNew'), err.message); }
};

(async () => {
  try { ME = await api('/api/me'); } catch (e) { return; }
  paintProfile();
  const pf = ME.prefs || {};                                     // preferințele contului au prioritate față de cele ale browserului
  if (pf.theme && pf.theme !== themeChoice()) { chooseTheme(pf.theme); paintTheme(); }
  if ((pf.lang === 'ro' || pf.lang === 'en') && pf.lang !== LANG) {
    try { localStorage.setItem('lang', pf.lang); if (localStorage.getItem('lang') === pf.lang) location.reload(); } catch (e) {}   // o singură reîncărcare; fără localStorage nu reîncărcăm (ar bucla)
  }
})();
