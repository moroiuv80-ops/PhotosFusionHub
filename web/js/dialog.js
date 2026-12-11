// ---------- dialog.js: un singur dialog accesibil (<dialog>) în locul confirm / prompt / alert (C20) ----------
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
