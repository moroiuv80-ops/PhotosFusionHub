// ---------- dialog.js: dialog accesibil (<dialog>) în locul confirm / prompt / alert (C20) + mesaje de stare și erori de câmp (C9, C10) ----------
// ask({ title?, body?, fields?, ok?, cancel?, danger? })
//   fără `fields` (confirmare): true | false
//   cu `fields`: { nume: valoare } | null (anulat); câmp = { name, label, value?, type?, hint?, placeholder?, required?, validate?(v, toate) -> mesaj de eroare | '' }
//   Eroarea apare lângă câmp (role=alert, aria-invalid) și dialogul rămâne deschis; Esc / „Renunță” = anulat.
// Textele (title, body, label, ok…) sunt nodurile DOM obișnuite, deci trec prin i18n ca orice alt text; `body` păstrează rândurile noi.
// Elementul <dialog> dă capcană de focus, Esc, fundal inert și întoarcerea focusului pe elementul care l-a deschis.
let ASK_N = 0;
function ask(o) {
  const { title = '', body = '', fields = [], ok = 'OK', cancel = 'Renunță', danger = false } = o;
  return new Promise(resolve => {
    const n = ++ASK_N, d = el('dialog', 'ask'), form = el('form'); form.method = 'dialog'; form.noValidate = true;
    const head = title ? el('h2', 'ask-t', title) : null, msg = body ? el('p', 'ask-b', body) : null;
    if (head) head.id = 'askT' + n; if (msg) msg.id = 'askB' + n;
    d.setAttribute('aria-labelledby', head ? head.id : msg ? msg.id : `askF${n}_0l`);   // fără titlu/corp: eticheta primului câmp
    if (head && msg) d.setAttribute('aria-describedby', msg.id);
    form.append(...[head, msg].filter(Boolean));
    const inputs = fields.map((f, i) => {
      const id = `askF${n}_${i}`, wrap = el('label', 'ask-f'), inp = f.type === 'textarea' ? el('textarea') : el('input');
      if (f.type !== 'textarea') inp.type = f.type || 'text'; else inp.rows = 3;
      inp.id = id; inp.className = 'field'; inp.name = f.name; inp.value = f.value ?? '';
      if (f.placeholder) inp.placeholder = f.placeholder;
      if (f.type === 'password') inp.autocomplete = 'new-password'; else { inp.autocomplete = 'off'; inp.spellcheck = false; }
      const err = el('div', 'ask-err'); err.id = id + 'e'; err.setAttribute('role', 'alert');
      const desc = [err.id], sp = el('span', '', f.label); sp.id = id + 'l'; wrap.append(sp, inp);
      if (f.hint) { const h = el('small', 'ask-h', f.hint); h.id = id + 'h'; desc.unshift(h.id); wrap.append(h); }
      inp.setAttribute('aria-describedby', desc.join(' ')); wrap.append(err);
      form.append(wrap); return { f, inp, err };
    });
    const no = el('button', 'btn', cancel || ''), yes = el('button', danger ? 'btn bad' : 'btn pri', ok), acts = el('div', 'ask-a');
    no.type = 'button'; yes.type = 'submit'; if (cancel) acts.append(no); acts.append(yes); form.append(acts); d.append(form);
    // focus: câmpul întâi; la o confirmare periculoasă „Renunță” (Enter nu șterge din greșeală); altfel butonul de confirmare
    (inputs.length ? inputs[0].inp : danger ? no : yes).setAttribute('autofocus', '');
    let out = null;
    no.onclick = () => d.close('cancel');
    form.addEventListener('submit', e => {
      e.preventDefault(); const vals = {}; let bad = null;
      inputs.forEach(({ f, inp }) => { vals[f.name] = f.type === 'password' ? inp.value : inp.value.trim(); });
      inputs.forEach(({ f, inp, err }) => {
        const v = vals[f.name], m = (f.required !== false && !v && 'Completează acest câmp.') || (v && f.validate ? f.validate(v, vals) : '') || '';
        err.textContent = m; inp.setAttribute('aria-invalid', m ? 'true' : 'false'); if (m && !bad) bad = inp;
      });
      if (bad) { bad.focus(); return; }
      out = vals; d.close('ok');
    });
    d.addEventListener('keydown', e => e.stopPropagation());   // Esc / taste în dialog nu ajung la scurtăturile din spate (lightbox, galerie)
    d.addEventListener('close', () => { d.remove(); resolve(d.returnValue === 'ok' ? (fields.length ? out : true) : (fields.length ? null : false)); });
    document.body.append(d); d.showModal();
    const first = inputs[0] && inputs[0].inp; if (first && first.select) first.select();
  });
}
// întrebare cu un singur câmp text: șirul curățat sau null (anulat). `opt`: { value, hint, ok, title, type, validate }
async function askText(label, opt = {}) {
  const r = await ask({ title: opt.title, ok: opt.ok, fields: [{ name: 'v', label, value: opt.value, hint: opt.hint, type: opt.type, validate: opt.validate }] });
  return r ? r.v : null;
}

// ---------- mesaje de stare și erori de câmp (WCAG 4.1.3, 3.3.1, 2.4.2) ----------
// announce(msg): text citit de cititorul de ecran din #live (role=status, politicos). Același mesaj la rând se ignoră, iar rafalele se comasează.
let announceT = 0, announceLast = '';
function announce(msg) {
  if (!msg || msg === announceLast) return; announceLast = msg; clearTimeout(announceT);
  announceT = setTimeout(() => { const l = document.getElementById('live'); if (l) l.textContent = msg; }, 400);
}
// titlul filei urmează vizualizarea curentă
function pageTitle(name) { document.title = name ? name + ' · PhotosFusionHub' : 'PhotosFusionHub'; }
// fieldError(input, mesaj): eroare lângă câmp, legată cu aria-describedby (role=alert, aria-invalid, focus pe câmp); dispare la următoarea tastare.
// fieldError(input) fără mesaj = curăță. Pentru ce nu e despre un câmp anume rămâne toast-ul.
function fieldError(inp, msg) {
  let anchor = inp.closest('label') || inp; const id = inp.id + 'Err'; if (anchor.parentElement && anchor.parentElement.classList.contains('row')) anchor = anchor.parentElement;   // într-un rând flex, eroarea vine după rând
  let box = document.getElementById(id);
  const ids = (inp.getAttribute('aria-describedby') || '').split(/\s+/).filter(x => x && x !== id);
  if (!msg) { if (box) box.remove(); inp.removeAttribute('aria-invalid'); if (ids.length) inp.setAttribute('aria-describedby', ids.join(' ')); else inp.removeAttribute('aria-describedby'); return false; }
  if (!box) { box = el('div', 'ferr'); box.id = id; box.setAttribute('role', 'alert'); anchor.after(box); }
  box.textContent = msg; inp.setAttribute('aria-invalid', 'true'); inp.setAttribute('aria-describedby', [...ids, id].join(' ')); inp.focus();
  inp.addEventListener('input', () => fieldError(inp), { once: true });
  return false;
}
// Tab-uri (WAI-ARIA): `tabMark` marchează tab-ul ales (aria-selected + roving tabindex); `tabKeys` leagă clicul și săgețile/Home/End pe o bară de [role=tab] cu data-k.
function tabMark(bar, k, focus) { bar.querySelectorAll('[role=tab]').forEach(t => { const on = t.dataset.k === k; t.setAttribute('aria-selected', String(on)); t.tabIndex = on ? 0 : -1; if (on && focus) t.focus(); }); }
function tabKeys(bar, select) {
  bar.addEventListener('click', e => { const t = e.target.closest('[role=tab]'); if (t) select(t.dataset.k); });
  bar.addEventListener('keydown', e => {
    const tabs = [...bar.querySelectorAll('[role=tab]')].filter(t => !t.hidden), i = tabs.indexOf(document.activeElement);
    const to = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: tabs.length - 1 }[e.key]; if (i < 0 || to === undefined) return;
    e.preventDefault(); e.stopPropagation(); select(tabs[(to + tabs.length) % tabs.length].dataset.k, true);
  });
}
