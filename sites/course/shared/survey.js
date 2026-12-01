// The placement survey page of the adult course: reads the form, suggests a route, shows it. Everything stays in this page:
// no network, no browser storage, no cookie. The only trace is the route NAME in the address (#route=a1), so that the
// suggestion can be bookmarked, shared or changed. Keyboard: a plain form (radio groups, check boxes, a text box, a button).
import { score, typedAll, routeFromLocation } from './survey-core.mjs';

const $ = (id) => document.getElementById(id);
const D = JSON.parse($('survey-data').textContent);
const form = $('survey-form');
const out = $('survey-result');

/** Text with `code` spans, as DOM nodes (no innerHTML). */
function rich(parent, text) {
  text.split('`').forEach((part, i) => { if (!part) return; if (i % 2) { const c = document.createElement('code'); c.textContent = part; parent.append(c); } else parent.append(document.createTextNode(part)); });
  return parent;
}
const el = (tag, attrs = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) { if (v === false || v == null) continue; if (k === 'class') e.className = v; else e.setAttribute(k, v === true ? '' : String(v)); }
  for (const k of kids) e.append(k.nodeType ? k : document.createTextNode(String(k)));
  return e;
};
const link = (href, text, primary) => el('a', { class: `btn${primary ? ' primary' : ''}`, href }, text);

function read() {
  const a = {};
  for (const it of D.items) {
    if (it.input === 'checkbox') a[it.id] = [...form.querySelectorAll(`input[name="${it.id}"]:checked`)].map((i) => i.value);
    else if (it.input === 'text') a[it.id] = form.querySelector(`input[name="${it.id}"]`).value;
    else { const c = form.querySelector(`input[name="${it.id}"]:checked`); a[it.id] = c ? c.value : ''; }
  }
  return a;
}

function show(route, answers) {
  const R = D.routes[route];
  out.textContent = '';
  const h = el('h2', { id: 'survey-result-h', tabindex: '-1' }, D.ui.resultTitle);
  out.append(h);
  out.append(el('h3', {}, R.title), rich(el('p'), R.text));
  const bar = el('p', { class: 'links' }, link(R.href, `${D.ui.startHere}: ${R.label}`, true));
  for (const alt of R.alt) bar.append(' ', link(alt.href, `${D.ui.orStart} ${alt.label}`, false));
  out.append(bar);
  out.append(el('p', { class: 'note' }, D.ui.notAGrade));
  if (answers) {
    const info = [];
    const s2 = D.items.find((i) => i.id === 's2');
    const miss = score(D.items.map((i) => ({ ...i })), answers).missing;
    if (s2 && miss.length) {
      const by = new Map();
      for (const s of miss) { const t = D.taught[s]; if (!t) continue; if (!by.has(t.lesson)) by.set(t.lesson, { href: t.href, signs: [] }); by.get(t.lesson).signs.push(s); }
      if (by.size) {
        const ul = el('ul');
        for (const [lesson, v] of by) ul.append(el('li', {}, ...v.signs.map((s, i) => { const c = document.createElement('code'); c.textContent = s; return i ? [', ', c] : [c]; }).flat(), ' → ', el('a', { href: v.href }, lesson)));
        info.push([D.ui.symbolsTitle, el('div', {}, el('p', {}, D.ui.symbolsText), ul)]);
      }
    }
    if (answers.s10 !== undefined) info.push([D.ui.keyboardTitle, el('p', {}, typedAll(D.typing, answers.s10) ? D.ui.keyboardOk : D.ui.keyboardHard)]);
    if (answers.s11 === 'some' || answers.s11 === 'no') info.push([D.ui.englishTitle, rich(el('p'), D.ui.englishText)]);
    if (answers.s12) info.push([D.ui.spokenTitle, el('p', {}, answers.s12 === 'yes' ? D.ui.spokenYes : D.ui.spokenNo)]);
    for (const [title, body] of info) out.append(el('h3', {}, title), body);
  }
  const again = el('button', { type: 'button', class: 'btn', id: 'survey-again' }, D.ui.again);
  out.append(el('p', { class: 'links' }, again, ' ', link(D.mapHref, D.ui.map, false)));
  again.addEventListener('click', () => {
    out.hidden = true;
    history.replaceState(null, '', location.pathname + location.search);
    form.hidden = false;
    form.querySelector('input').focus();
  });
  out.hidden = false;
  form.hidden = !answers ? false : true;
  history.replaceState(null, '', `${location.pathname}${location.search}#route=${route}`);
  h.focus();
}

form.addEventListener('submit', (e) => {
  e.preventDefault();
  const answers = read();
  show(score(D.items, answers).route, answers);
});

// an address that already names a route: show it (the visitor may have bookmarked it) and keep the form for changing it
const fromUrl = routeFromLocation(location.hash, location.search);
if (fromUrl) { show(fromUrl, null); form.hidden = false; }
