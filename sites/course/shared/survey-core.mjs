// The placement survey of the adult course (course plan v2, section 3): pure routing logic, shared by the page (survey.js)
// and the CI (sites/test/course_check.mjs). It ROUTES, it does not rate: nothing here measures talent, and every answer
// is only used to suggest a first lesson. No DOM, no storage, no network.

/** The routes. `a0`: the warm-up; `a1`: decisions and loops; `fast`: experienced programmers. */
export const ROUTES = ['a0', 'a1', 'fast'];

/** Normalised answers: { s1: 'none' | 'little' | 'lang', s2: ['<', ...], s3..s9: option value or '' (not sure / not answered),
 *  s10: typed text, s11, s12 }. `items` is the survey's `items` list (with `answer` for the predictions). */
export function score(items, answers) {
  const right = {};
  for (const it of items) if (it.type === 'predict') right[it.id] = answers[it.id] !== undefined && answers[it.id] === it.answer;
  const exp = answers.s1 || 'none';
  const basics = ['s3', 's4', 's5'].every((id) => right[id]);
  const all = Object.values(right).every(Boolean);
  let route;
  if (exp === 'none' || !basics) route = 'a0';
  else if (exp === 'lang' && all) route = 'fast';
  else route = 'a1';
  const ticked = new Set(answers.s2 || []);
  const s2 = items.find((i) => i.id === 's2');
  const missing = s2 ? s2.options.map((o) => o.v).filter((v) => !ticked.has(v)) : [];
  return { route, right, missing, expert: exp };
}

/** Did the visitor type every character of `want` (spaces ignored)? */
export function typedAll(want, typed) {
  return String(typed || '').replace(/\s+/g, '') === want;
}

/** `#route=a1` or `?route=a1` of an address: a route name, or null. Nothing else is read from an address. */
export function routeFromLocation(hash, search) {
  const m = /(?:^|[#?&])route=([a-z0-9]+)/.exec(`${hash || ''}&${search || ''}`);
  return m && ROUTES.includes(m[1]) ? m[1] : null;
}
