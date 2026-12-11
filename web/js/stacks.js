// ---------- stive: poze aproape identice (rafale, variante) strânse sub o copertă; membrii se văd doar în „Deschide stiva” ----------
// Serverul ascunde membrii ne-copertă din galerie (`Store::create_stack`); aici: crearea din selecție, panoul din vizualizator și desfacerea.
let stackSeq = 0;
async function stackSelected() {
  const its = selItems();
  if (its.length < 2) { toast(tr('Alege cel puțin două poze pentru o stivă.'), 4000); return; }
  try { await impPost('/api/stacks', { ids: its.map(i => i.id), cover: its[0].id, kind: 'manual' }); clearSel(); toast(tr('Stivă creată din ' + its.length + ' poze')); refilter(); }
  catch (e) { toast(e.message, 5000); }
}
// după o schimbare care poate desface stiva, ieșim din vizualizarea ei și reîncărcăm galeria
function stackLeave(msg) { S.stack = null; closeLb(); toast(tr(msg)); renderActive(); refilter(); }
async function stackDissolve() {
  if (!S.stack || !await ask({ body: tr('Desfaci stiva? Pozele rămân în bibliotecă, doar nu mai sunt grupate.'), ok: 'Desface', danger: true })) return;
  try { await api(`/api/stacks/${S.stack.id}`, { method: 'DELETE' }); stackLeave('Stiva a fost desfăcută'); } catch (e) { toast(e.message, 5000); }
}
// panoul „Stivă” din bara laterală a vizualizatorului: doar pentru o copertă de stivă sau când vezi o stivă deschisă
async function stackPanel(it) {
  const box = $('#lbStackBox'), seq = ++stackSeq; box.hidden = true;
  if (!(it.stack > 1) && !S.stack) return;
  let info; try { info = await api(`/api/photo/${it.id}/stack`); } catch (e) { return; }
  if (seq !== stackSeq || S.items[S.cur] !== it || !info) return;
  const n = info.members.length, isCover = info.cover === it.id, open = !!(S.stack && S.stack.id === info.id);
  $('#lbStackTxt').textContent = tr(isCover ? 'Coperta unei stive de ' + n + ' poze.' : 'Face parte dintr-o stivă de ' + n + ' poze.');
  $('#stkOpen').hidden = open; $('#stkCover').hidden = isCover;
  $('#stkOpen').onclick = () => { S.stack = { id: info.id, n }; clearSel(); closeLb(); renderActive(); refilter(); };
  $('#stkCover').onclick = async () => { try { await impPost(`/api/stacks/${info.id}/cover`, { photo_id: it.id }); closeLb(); toast(tr('Copertă schimbată')); refilter(); } catch (e) { toast(e.message, 5000); } };
  $('#stkOut').onclick = async () => { try { await impPost(`/api/photo/${it.id}/unstack`, {}); stackLeave('Poza a fost scoasă din stivă'); } catch (e) { toast(e.message, 5000); } };
  $('#stkDel').onclick = async () => { if (!await ask({ body: tr('Desfaci stiva? Pozele rămân în bibliotecă, doar nu mai sunt grupate.'), ok: 'Desface', danger: true })) return;
    try { await api(`/api/stacks/${info.id}`, { method: 'DELETE' }); stackLeave('Stiva a fost desfăcută'); } catch (e) { toast(e.message, 5000); } };
  box.hidden = false;
}

// ---------- panoul „Stive propuse” (perechi după nume și rafale; detecția e pe server, în `stacks.rs`) ----------
const STK = { offset: 0, total: 0, changed: false };
const stkThr = () => +$('#stkThr').value;
function stkOpen() { $('#stk').classList.add('open'); STK.changed = false; stkLoad(true); }
function stkClose() { if (!$('#stk').classList.contains('open')) return; $('#stk').classList.remove('open'); if (STK.changed && S.view === 'library') refilter(); }
$('#stkClose').onclick = stkClose; $('#stk').addEventListener('click', e => { if (e.target.id === 'stk') stkClose(); });
$('#stkThr').oninput = () => { $('#stkThrV').textContent = stkThr().toFixed(2); };
$('#stkScan').onclick = () => stkLoad(true);
$('#stkMore').onclick = () => stkLoad(false);
function stkStatus() {
  $('#stkStat').textContent = tr(STK.total ? STK.total + ' sugestii (prag ' + stkThr().toFixed(2) + ')' : 'Nicio sugestie la acest prag.');
  $('#stkAll').hidden = !STK.total;
}
async function stkLoad(reset) {
  if (reset) { STK.offset = 0; $('#stkList').replaceChildren(); $('#stkStat').textContent = tr('Se caută…'); }
  try {
    const r = await api(`/api/stacks/suggest?thr=${stkThr()}&offset=${STK.offset}&limit=20`);
    STK.total = r.total; STK.offset += r.groups.length; r.groups.forEach(g => $('#stkList').appendChild(stkGroup(g)));
    $('#stkMore').hidden = STK.offset >= r.total; stkStatus();
  } catch (e) { toast(e.message, 5000); }
}
function stkGroup(g) {
  const box = el('div', 'dgrp'), head = el('div', 'row'), mem = el('div', 'dmembers'); let cover = g.ids[0];
  head.append(el('b', '', tr((g.kind === 'pair' ? 'Pereche · ' : 'Rafală · ') + g.members.length + ' poze')), el('span', 'sub', tr(g.kind === 'pair' ? 'același nume, formate diferite' : 'poze făcute una după alta')));
  const paint = () => mem.querySelectorAll('.dmem').forEach(m => { m.classList.toggle('keep', +m.dataset.id === cover); m.querySelector('.rk span').textContent = tr(+m.dataset.id === cover ? 'Copertă' : ''); });
  g.members.forEach(m => {
    const c = el('div', 'dmem'); c.dataset.id = m.id; const img = el('img'); img.loading = 'lazy'; img.src = '/api/thumb/' + m.id; img.title = m.name;
    const di = el('div', 'di'); di.append(el('b', '', (m.fav ? '♥ ' : '') + m.name), el('span', '', m.rel), el('span', '', `${m.w}×${m.h} · ${fmtSize(m.size)} · ${m.date}`));
    const rk = el('label', 'rk'), r = el('input'); r.type = 'radio'; r.name = 'stk-' + g.key; r.checked = m.id === cover; r.onchange = () => { cover = m.id; paint(); }; rk.append(r, el('span', ''));
    c.append(img, di, rk); c.onclick = () => { r.checked = true; cover = m.id; paint(); }; mem.appendChild(c);
  });
  const done = () => { box.remove(); STK.total = Math.max(0, STK.total - 1); STK.offset = Math.max(0, STK.offset - 1); stkStatus(); if (!$('#stkList').children.length && STK.total) stkLoad(true); };
  const act = el('div', 'row'), ok = el('button', 'btn pri sm', 'Acceptă'), ign = el('button', 'btn sm', 'Ignoră');
  ok.onclick = async () => { try { await impPost('/api/stacks/apply', { groups: [{ ids: [cover, ...g.ids.filter(i => i !== cover)], kind: g.kind }] }); STK.changed = true; done(); } catch (e) { toast(e.message, 5000); } };
  ign.onclick = async () => { try { await impPost('/api/stacks/ignore', { ids: g.ids }); done(); } catch (e) { toast(e.message, 5000); } };
  act.append(ok, ign); box.append(head, mem, act); paint(); return box;
}
$('#stkAll').onclick = async () => {
  if (!STK.total || !await ask({ body: tr('Creezi ' + STK.total + ' stive din toate sugestiile?'), ok: 'Creează' })) return;
  try { const r = await impPost('/api/stacks/apply', { all: true, thr: stkThr() }); STK.changed = true; toast(tr('Stive create: ' + r.created + ' (sărite: ' + r.skipped + ')')); stkLoad(true); } catch (e) { toast(e.message, 5000); }
};
