// The course glossary (D-46): one file, sites/course/glossary.json. Lesson files, starters, checks and messages refer to
// terms by id; a build step produces the text of one language.
//   {{id}}        the term in the lesson's language (an identifier, a program output, a marker word or a word of the prose)
//   {{say:===}}   how to read an operator aloud ("is equal to"): an explanation, never a translation of the language
//   {{ps:===}}    the whole phrase "`===` is read "is equal to"" (the read-aloud item)
// Keywords and built-ins are never in the glossary. Pure functions only (no DOM), used by the build and by the CI.
import fs from 'node:fs';
import path from 'node:path';

const TOKEN = /\{\{(say:|ps:)?([^{}\n]+?)\}\}/g;

export function loadGlossary(courseDir) {
  return JSON.parse(fs.readFileSync(path.join(courseDir, 'glossary.json'), 'utf8'));
}

/** Substitute the tokens of `text` for language `lang`. `used` (a Set) collects the term ids and `sym:` ids that were used.
 *  Throws on an id that is not defined or has no entry in the language: the build must fail, never print `{{...}}`. */
export function subst(text, lang, gl, used = null) {
  return String(text).replace(TOKEN, (all, mode, id) => {
    id = id.trim();
    if (mode) {
      const s = gl.symbols[id];
      if (!s || s[lang] === undefined) throw new Error(`glossary: no reading of "${id}" in "${lang}" (${all})`);
      if (used) used.add('sym:' + id);
      return mode === 'say:' ? s[lang] : (gl.meta.readAs[lang] || gl.meta.readAs.en).replace('{sym}', id).replace('{say}', s[lang]);
    }
    const t = gl.terms[id];
    if (!t || t[lang] === undefined) throw new Error(`glossary: term "${id}" is not defined for "${lang}" (${all})`);
    if (used) used.add(id);
    return t[lang];
  });
}

/** Term ids a text refers to (without substituting). */
export function refsOf(text) {
  return [...String(text).matchAll(TOKEN)].map((m) => (m[1] ? 'sym:' : '') + m[2].trim());
}

/** Problems of the glossary itself. `isIdent(text)` (optional): true when the runner accepts `let <text> = 1;`. */
export function validateGlossary(gl, isIdent = null) {
  const errs = [];
  const langs = gl.meta.langs;
  const seen = {};
  for (const [id, t] of Object.entries(gl.terms)) {
    if (!/^[A-Za-z][A-Za-z0-9]*$/.test(id)) errs.push(`glossary: term id "${id}" is not a plain identifier`);
    if (!['ident', 'output', 'marker', 'comment', 'word'].includes(t.kind)) errs.push(`glossary: "${id}" has unknown kind "${t.kind}"`);
    for (const l of langs) {
      const v = t[l];
      if (typeof v !== 'string' || !v) { errs.push(`glossary: "${id}" has no "${l}" entry`); continue; }
      if (gl.meta.asciiKinds.includes(t.kind) && /[^\x20-\x7e]/.test(v)) errs.push(`glossary: "${id}" (${t.kind}, ${l}) is not ASCII: "${v}"`);
      if (t.kind === 'ident' || t.kind === 'marker') {
        if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(v)) errs.push(`glossary: "${id}" (${l}) is not a valid identifier: "${v}"`);
        else {
          if (gl.meta.reserved.includes(v)) errs.push(`glossary: "${id}" (${l}) is a reserved word: "${v}"`);
          if (t.kind === 'ident' && isIdent && !isIdent(v)) errs.push(`glossary: "${id}" (${l}) is not accepted by the checker as a name (a keyword?): "${v}"`);
          const key = l + ':' + v;
          if (seen[key]) errs.push(`glossary: "${id}" and "${seen[key]}" are both "${v}" in ${l} (identifiers must be unique per language)`);
          else seen[key] = id;
        }
      }
    }
  }
  for (const [s, v] of Object.entries(gl.symbols)) for (const l of langs) if (!v[l]) errs.push(`glossary: symbol "${s}" has no spoken form in ${l}`);
  return errs;
}

/** A whole JSON-ish object: substitute in every string value (the messages, hints). */
export function substDeep(o, lang, gl, used) {
  if (typeof o === 'string') return subst(o, lang, gl, used);
  if (Array.isArray(o)) return o.map((x) => substDeep(x, lang, gl, used));
  if (o && typeof o === 'object') return Object.fromEntries(Object.entries(o).map(([k, v]) => [k, substDeep(v, lang, gl, used)]));
  return o;
}
