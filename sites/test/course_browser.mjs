// Browser test of the course (8.W2): serves dist/oxiscript with the real `_headers` rules (like csp_browser.mjs), opens lessons
// at phone and desktop size in EN and PL, types a wrong and a right answer, presses Check answers, and screenshots each step.
// Also: an endless loop in the visitor's code must not hang Check (per-check timeout, worker respawn), a compile error is shown
// with a link to its reason-code page, and the page must have no CSP violation or console error.
// Needs playwright-core: PLAYWRIGHT_CORE=/path/to/node_modules/playwright-core, PLAYWRIGHT_CHROMIUM=/path/to/chrome-headless-shell.
// Env: SITES_DIST (default sites/dist), SHOTS (screenshot directory; none if unset), PORT (default 18790).
import fs from 'node:fs';
import path from 'node:path';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';
import { loadCourse, loadNewCourses } from '../course/lessons.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const DIST = process.env.SITES_DIST || path.join(HERE, '../dist');
const SHOTS = process.env.SHOTS || '';
const CORE = process.env.PLAYWRIGHT_CORE;
let chromium;
try { ({ chromium } = createRequire(import.meta.url)(CORE)); } catch { console.log('SKIP course_browser: playwright-core not found (set PLAYWRIGHT_CORE)'); process.exit(0); }
const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.wasm': 'application/wasm', '.xml': 'application/xml', '.txt': 'text/plain', '.svg': 'image/svg+xml' };
const globToRe = (g) => new RegExp('^' + g.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*') + '$');
const root = path.join(DIST, 'oxiscript');
const rules = [];
{
  let cur = null;
  for (const line of fs.readFileSync(path.join(root, '_headers'), 'utf8').split('\n')) {
    if (!line.trim() || line.startsWith('#')) continue;
    if (!/^\s/.test(line)) { cur = { re: globToRe(line.trim()), h: [] }; rules.push(cur); } else if (cur) { const i = line.indexOf(':'); cur.h.push([line.slice(0, i).trim(), line.slice(i + 1).trim()]); }
  }
}
const srv = http.createServer((req, res) => {
  const u = decodeURIComponent(new URL(req.url, 'http://x').pathname);
  let f = path.join(root, u);
  if (!f.startsWith(root)) { res.writeHead(403); return res.end(); }
  if (u.endsWith('/')) f = path.join(f, 'index.html');
  const ok = fs.existsSync(f) && fs.statSync(f).isFile();
  if (!ok) f = path.join(root, '404.html');
  const merged = {};
  for (const r of rules) if (r.re.test(u)) for (const [k, v] of r.h) merged[k] = merged[k] ? merged[k] + ', ' + v : v;
  res.writeHead(ok ? 200 : 404, { 'Content-Type': MIME[path.extname(f)] || 'application/octet-stream', ...merged });
  res.end(fs.readFileSync(f));
});
const port = Number(process.env.PORT || 18790);
await new Promise((r) => srv.listen(port, '127.0.0.1', r));
const base = `http://127.0.0.1:${port}`;
const browser = await chromium.launch({ executablePath: process.env.PLAYWRIGHT_CHROMIUM, args: ['--no-sandbox'] });
let bad = 0;
const fail = (m) => { bad++; console.log('  FAIL ' + m); };
const shot = async (page, name) => { if (SHOTS) { fs.mkdirSync(SHOTS, { recursive: true }); await page.screenshot({ path: path.join(SHOTS, name + '.png'), fullPage: true }); } };
const course = loadCourse();
const PLABELS = { en: { stepCheck: 'Check', fixCardBtn: 'Explain this error' }, pl: { stepCheck: 'Sprawdź', fixCardBtn: 'Wyjaśnij ten błąd' } };
const L_ = (lang) => PLABELS[lang];
const states = async (page) => page.$$eval('#ls-checks li', (lis) => lis.map((l) => l.dataset.state));
const setCode = async (page, text) => { await page.fill('#pg-src', text); };
const waitDone = async (page, ms = 60000) => page.waitForFunction(() => !document.getElementById('ls-check').disabled && document.querySelectorAll('#ls-checks li[data-state="checking"]').length === 0, null, { timeout: ms });

for (const [label, viewport] of process.env.ONLY_V2 ? [] : [['desktop', { width: 1100, height: 900 }], ['phone', { width: 390, height: 800 }]]) {
  for (const lang of ['en', 'pl']) {
    const ctx = await browser.newContext({ viewport });
    const page = await ctx.newPage();
    const problems = [];
    page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') problems.push('console: ' + m.text()); });
    page.on('pageerror', (e) => problems.push('pageerror: ' + e.message));
    const prefix = lang === 'en' ? '' : '/pl';
    for (const [lv, ls] of [['zero', '03-decisions'], ['craftsman', '05-calculator']]) {
      const L = course.find((x) => x.id === lv).lessons.find((x) => x.id === ls);
      const tag = `${label}-${lang}-${lv}-${ls}`;
      await page.goto(`${base}${prefix}/course/${lv}/${ls}/`);
      await page.waitForFunction(() => !document.getElementById('ls-check').disabled, null, { timeout: 30000 });
      if ((await page.inputValue('#pg-src')) !== L.starter) fail(`${tag}: editor does not start with the starter`);
      await shot(page, `${tag}-1-start`);
      // 1. the starter: every check that should fail fails (at least one red), none passes by accident of the page
      await page.click('#ls-check'); await waitDone(page);
      let st = await states(page);
      if (!st.includes('fail') && !st.includes('trap')) fail(`${tag}: starter shows no failing check (${st})`);
      await shot(page, `${tag}-2-wrong`);
      // 2. the solution: all green
      await setCode(page, L.solution);
      await page.click('#ls-check'); await waitDone(page);
      st = await states(page);
      if (!st.every((s) => s === 'pass')) fail(`${tag}: solution not all green (${st})`);
      await shot(page, `${tag}-3-right`);
      // 3. Run shows output
      await page.click('#ls-run');
      await page.waitForFunction(() => !document.getElementById('pg-output').hidden && document.getElementById('pg-out').textContent.length > 0, null, { timeout: 30000 });
    }
    // an endless loop does not hang Check; the other lessons' checks still report (here: all fail or trap, but the page recovers)
    {
      const L = course.find((x) => x.id === 'zero').lessons.find((x) => x.id === '03-decisions');
      await page.goto(`${base}${prefix}/course/zero/03-decisions/`);
      await page.waitForFunction(() => !document.getElementById('ls-check').disabled, null, { timeout: 30000 });
      await setCode(page, L.solution.replace('function sumTo(n: i32): i32 {', 'function sumTo(n: i32): i32 {\n  while (true) {\n  }'));
      await page.click('#ls-check'); await waitDone(page, 90000);
      const st = await states(page);
      if (!(st[0] === 'pass' && st[2] === 'pass' && (st[1] === 'trap'))) fail(`${label}-${lang}: endless loop in one check should be a trap only for it (${st})`);
      await shot(page, `${label}-${lang}-loop`);
      // a missing function is named with its signature (G4)
      await setCode(page, L.solution.replaceAll('sumTo(', 'sumTo2('));
      await page.click('#ls-check');
      await page.waitForSelector('#pg-diags li', { timeout: 30000 });
      if (!(await page.textContent('#pg-diags')).includes('sumTo(n: i32): i32')) fail(`${label}-${lang}: missing-function message lacks the signature`);
      // a compile error is shown with a link to its code page
      await setCode(page, L.solution.replace('return "positive";', 'return 5;'));
      await page.click('#ls-check');
      await page.waitForSelector('#pg-diags li a', { timeout: 30000 });
      const href = await page.getAttribute('#pg-diags li a', 'href');
      if (!/\/reference\/codes\/OXS-[EW]\d{4}\/$/.test(href)) fail(`${label}-${lang}: diagnostic code link ${href}`);
      const r = await page.goto(base + href);
      if (r.status() !== 200) fail(`${label}-${lang}: ${href} -> ${r.status()}`);
      await shot(page, `${label}-${lang}-codepage`);
    }
    if (problems.length) fail(`${label}-${lang}: ${problems.slice(0, 4).join(' | ')}`);
    await ctx.close();
  }
}

// ---- the new courses (D-46): every step kind by KEYBOARD, a wrong answer with its sentence, the fix as the last rung, the ladder
{
  const v2 = loadNewCourses();
  for (const [label, viewport] of [['desktop', { width: 1100, height: 900 }], ['phone', { width: 390, height: 800 }]]) {
    for (const lang of ['en', 'pl']) {
      const ctx = await browser.newContext({ viewport });
      const page = await ctx.newPage();
      const problems = [];
      page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') problems.push('console: ' + m.text()); });
      page.on('pageerror', (e) => problems.push('pageerror: ' + e.message));
      const prefix = lang === 'en' ? '' : '/pl';
      for (const c of v2.courses) for (const L of c.lessons) {
        if (process.env.ONLY_V2 && !new RegExp(process.env.ONLY_V2).test(L.meta.id)) continue;
        const tag = `${label}-${lang}-${c.id}-${L.slug}`;
        const code = L.code[lang];
        await page.goto(`${base}${prefix}/course/${c.id}/${L.slug}/`);
        await page.waitForFunction(() => !document.getElementById('ls-check').disabled, null, { timeout: 30000 });
        await shot(page, `${tag}-1-top`);
        // steps, keyboard only
        for (const s of L.steps[lang]) {
          const host = page.locator(`.step[data-step-id="${s.id}"]`);
          if (s.type === 'predict') {
            if (s.mode === 'choice') {
              // a wrong option first: the sentence of its misconception appears, then the answer is shown
              await host.locator(`input[value="${s.answer}"]`).focus();
              await page.keyboard.press('Space');
            } else await host.locator('input[type=text]').fill(s.value);
            await host.locator('button[type=submit]').focus(); await page.keyboard.press('Enter');
          } else if (s.type === 'trace') {
            const ins = host.locator('input.step-cell'); let k = 0;
            for (const r of s.rows) for (const cc of r.cells) if (!cc.given) { await ins.nth(k++).fill(cc.v); }
            await host.locator('button', { hasText: L_(lang).stepCheck }).focus(); await page.keyboard.press('Enter');
          } else if (s.type === 'parsons') {
            for (let i = 0; i < s.lines.length; i++) {
              for (let guard = 0; guard < 10; guard++) {
                const now = await host.locator('.step-pline code').allTextContents();
                const at = now.findIndex((t, k) => k >= i && t === s.lines[i]);   // lines may repeat (turtle commands)
                if (at <= i) break;
                await host.locator('.step-pline').nth(at).focus();
                await page.keyboard.press('Alt+ArrowUp');
              }
            }
            await host.locator('button', { hasText: L_(lang).stepCheck }).focus(); await page.keyboard.press('Enter');
          } else if (s.type === 'faded') {
            const ins = host.locator('input.step-gap');
            for (let i = 0; i < s.answers.length; i++) await ins.nth(i).fill(s.answers[i][0]);
            await host.locator('button', { hasText: L_(lang).stepCheck }).focus(); await page.keyboard.press('Enter');
          }
          const st = await host.locator('.step-result').getAttribute('data-state');
          if (st !== 'ok') fail(`${tag}: step ${s.id} (${s.type}) did not end ok (${st})`);
        }
        const prog = await page.textContent('[data-steps-progress]');
        if (!new RegExp(`${L.steps[lang].length}\\D+${L.steps[lang].length}`).test(prog)) fail(`${tag}: progress "${prog}"`);
        await shot(page, `${tag}-2-steps-done`);
        // a predict with a wrong answer shows the misconception sentence
        const probe = L.steps[lang].find((s) => s.type === 'predict' && s.mode === 'choice');
        if (probe) {
          await page.reload();
          await page.waitForFunction(() => !document.getElementById('ls-check').disabled, null, { timeout: 30000 });
          const wrongIdx = probe.options.findIndex((_, i) => i !== probe.answer && probe.tags[i]);
          if (wrongIdx >= 0) {
            const host = page.locator(`.step[data-step-id="${probe.id}"]`);
            await host.locator(`input[value="${wrongIdx}"]`).check();
            await host.locator('button[type=submit]').click();
            const txt = await host.locator('.step-result').textContent();
            const expectText = ((probe.why && probe.why[wrongIdx]) || v2.msgs[lang].tags[probe.tags[wrongIdx]]).replace(/[`*]/g, '').slice(0, 25);
            if (!txt.includes(expectText)) fail(`${tag}: the reason / misconception sentence of the wrong option is missing: ${txt}`);
            await shot(page, `${tag}-3-predict-wrong`);
          }
        }
        // make step: starter fails, wrong solution shows the tag sentence, the solution passes
        await page.fill('#pg-src', code.starter);
        await page.click('#ls-check'); await waitDone(page);
        let st = await states(page);
        if (!st.includes('fail')) fail(`${tag}: starter shows no failing check (${st}; messages: ${JSON.stringify(await page.$$eval('#ls-checks li .msg', (xs) => xs.map((x) => x.textContent)))}; status: ${await page.textContent('#pg-status')})`);
        // the hint ladder: H1 opens after the failed Check; H2 stays locked until a second failed Check (a different source)
        const rung = (k) => page.locator(`[data-rung="${k}"]`);
        if (await rung('h1').isDisabled()) fail(`${tag}: H1 should be usable after a failed check`);
        if (!(await rung('h2').isDisabled())) fail(`${tag}: H2 must be locked before H1 is opened`);
        await rung('h1').click();
        if (!(await rung('h2').isDisabled())) fail(`${tag}: H2 must stay locked until a second failed check`);
        const w = code.wrong.find((x) => x.tag);
        if (w) {
          await page.fill('#pg-src', w.src);
          await page.click('#ls-check'); await waitDone(page);
          const msgs = await page.$$eval('#ls-checks li .msg', (xs) => xs.map((x) => x.textContent));
          if (!msgs.some((m) => m.includes(v2.msgs[lang].tags[w.tag].replace(/[`*]/g, '').slice(0, 25)))) fail(`${tag}: wrong solution ${w.name} shows no sentence for ${w.tag}: ${msgs}`);
          await shot(page, `${tag}-4-wrong`);
        }
        // the H4b rung must still be locked
        if (!(await page.locator('[data-rung="h4b"]').isDisabled())) fail(`${tag}: H4b must still be locked`);
        if (await page.locator('[data-rung="h2"]').isDisabled()) fail(`${tag}: H2 should unlock after H1 and a second failed check`);
        await shot(page, `${tag}-5-hints`);
        // the fix: a missing semicolon. First the sentence only; the exact edit appears only after the explanation was opened AND the error came twice
        const bad = code.solution.replace(/;\s*(\/\/[^\n]*)?\n/, (m0, cm) => (cm ? ' ' + cm : '') + '\n');
        await page.fill('#pg-src', bad);
        await page.click('#ls-run');
        await page.waitForSelector('#pg-diags li .learner-sentence', { timeout: 30000 });
        if (await page.locator('.fixbox').count()) fail(`${tag}: a fix is offered at the first appearance`);
        await page.locator('.fixrung button', { hasText: L_(lang).fixCardBtn }).click();
        await page.waitForSelector('.card-explain');
        await page.click('#ls-run'); await page.waitForSelector('#pg-diags li');
        if (await page.locator('.fixbox').count() === 0) fail(`${tag}: no fix after the error repeated and its explanation was opened`);
        await shot(page, `${tag}-6-fix`);
        await page.locator('.fixbox button').click();
        if ((await page.inputValue('#pg-src')) === bad) fail(`${tag}: the fix did not change the text`);
        const afterFix = await states(page);
        if (afterFix.some((x) => x === 'pass')) fail(`${tag}: applying a fix must not pass any check`);
        // the solution passes everything
        await page.fill('#pg-src', code.solution);
        await page.click('#ls-check'); await waitDone(page);
        st = await states(page);
        if (!st.every((x) => x === 'pass')) fail(`${tag}: solution not all green (${st})`);
        await shot(page, `${tag}-7-right`);
        await page.click('#ls-run');
        if (L.mode === 'image') {
          // a drawing lesson: Run shows the picture; it must not be blank (a canvas with only one colour)
          await page.waitForFunction(() => { const p = document.getElementById('ls-pic'); return p && !p.hidden; }, null, { timeout: 30000 });
          await page.waitForTimeout(600);
          const colours = await page.evaluate(() => { const c = document.getElementById('ls-canvas'); const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; const set = new Set(); for (let i = 0; i < d.length; i += 4) set.add(d[i] * 65536 + d[i + 1] * 256 + d[i + 2]); return set.size; });
          if (colours < 2) fail(`${tag}: the Run picture is blank`);
          await shot(page, `${tag}-8-run-picture`);
        } else await page.waitForFunction(() => !document.getElementById('pg-output').hidden && document.getElementById('pg-out').textContent.length > 0, null, { timeout: 30000 });
        // no horizontal page scroll
        const over = await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
        if (over) fail(`${tag}: horizontal page scroll`);
      }
      if (problems.length) fail(`v2 ${label}-${lang}: ${problems.slice(0, 4).join(' | ')}`);
      await ctx.close();
    }
  }
}

// ---- the placement survey (adults): by KEYBOARD only, the route in the address, nothing stored, no horizontal scroll
{
  const v2 = loadNewCourses();
  const S = v2.survey.adults;
  const right = { s3: '1', s4: '2', s5: 'false', s6: '123', s7: '31', s8: 'B', s9: 'returns' };
  for (const [label, viewport] of [['desktop', { width: 1100, height: 900 }], ['phone', { width: 390, height: 800 }]]) {
    for (const lang of ['en', 'pl']) {
      const ctx = await browser.newContext({ viewport });
      const page = await ctx.newPage();
      const problems = [];
      page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') problems.push('console: ' + m.text()); });
      page.on('pageerror', (e) => problems.push('pageerror: ' + e.message));
      const prefix = lang === 'en' ? '' : '/pl';
      const url = `${base}${prefix}/course/adults/start/`;
      const tag = `${label}-${lang}-survey`;
      const key = async (name, value) => { const inp = page.locator(`input[name="${name}"][value="${value}"]`); await inp.focus(); await page.keyboard.press('Space'); };
      const answerAll = async (a) => {
        await key('s1', a.s1);
        for (const sym of a.s2) await key('s2', sym);
        for (const id of Object.keys(right)) await key(id, a[id] ?? right[id]);
        await page.locator('input[name="s10"]').fill(a.s10);
        await key('s11', 'some'); await key('s12', 'yes');
      };
      await page.goto(url);
      await shot(page, `${tag}-1-top`);
      if ((await page.locator('fieldset.survey-q').count()) !== 12) fail(`${tag}: expected 12 questions`);
      // every control is reachable by Tab and has a label (a radio/check box/text box with no accessible name is a failure)
      const unnamed = await page.$$eval('#survey-form input', (xs) => xs.filter((i) => !i.labels || !i.labels.length).length);
      if (unnamed) fail(`${tag}: ${unnamed} control(s) without a label`);
      // 1. an experienced programmer: all right -> fast
      await answerAll({ s1: 'lang', s2: ['<', '>', '<=', '>=', '!==', '&&', '||', '!', '%'], s10: '`{}|&%' });
      await page.locator('#survey-go').focus(); await page.keyboard.press('Enter');
      await page.waitForSelector('#survey-result:not([hidden])');
      if (!/route=fast$/.test(page.url())) fail(`${tag}: route fast not in the address (${page.url()})`);
      if (!(await page.textContent('#survey-result')).includes(S[lang].ui.routes.fast.title)) fail(`${tag}: no fast suggestion`);
      await shot(page, `${tag}-2-fast`);
      // 2. a newcomer who is unsure of the symbols and a keyboard that fails -> a0, with the unticked signs named and linked
      await page.click('#survey-again');
      await key('s1', 'none');
      for (const sym of ['<=', '>=', '!==', '&&', '||', '!', '%']) await key('s2', sym); // untick: the signs the newcomer cannot read
      await page.locator('input[name="s10"]').fill('`{}');
      await key('s5', 'true'); await key('s3', '5');
      await page.locator('#survey-go').focus(); await page.keyboard.press('Enter');
      await page.waitForSelector('#survey-result:not([hidden])');
      if (!/route=a0$/.test(page.url())) fail(`${tag}: route a0 not in the address (${page.url()})`);
      const res = await page.textContent('#survey-result');
      if (!res.includes(S[lang].ui.symbolsTitle)) fail(`${tag}: unticked signs are not listed`);
      if (!res.includes(S[lang].ui.keyboardHard)) fail(`${tag}: the keyboard note is missing`);
      const links = await page.$$eval('#survey-result a', (xs) => xs.map((a) => a.getAttribute('href')));
      if (!links.some((h) => /\/course\/adults\/a0-1\/$/.test(h)) || !links.some((h) => /\/course\/adults\/a0-4\/$/.test(h))) fail(`${tag}: lesson links missing: ${links}`);
      await shot(page, `${tag}-3-a0`);
      // 3. a middle case -> a1; the address alone brings the suggestion back (bookmark); nothing is stored
      await page.click('#survey-again');
      await key('s1', 'little');
      for (const [id, v] of Object.entries(right)) await key(id, v);
      await page.locator('#survey-go').focus(); await page.keyboard.press('Enter');
      await page.waitForSelector('#survey-result:not([hidden])');
      if (!/route=a1$/.test(page.url())) fail(`${tag}: route a1 not in the address (${page.url()})`);
      await page.goto(`${url}#route=a1`);
      await page.waitForSelector('#survey-result:not([hidden])');
      if (!(await page.textContent('#survey-result')).includes(S[lang].ui.routes.a1.title)) fail(`${tag}: the address does not bring back the suggestion`);
      const stored = await page.evaluate(() => { try { return [localStorage.length, sessionStorage.length, document.cookie.length]; } catch (e) { return [0, 0, 0]; } });
      if (stored.some((n) => n)) fail(`${tag}: the page stored something ${stored}`);
      await shot(page, `${tag}-4-a1-from-address`);
      const over = await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
      if (over) fail(`${tag}: horizontal page scroll`);
      // the course index links the survey first
      await page.goto(`${base}${prefix}/course/`);
      const first = await page.$eval('#course-adults a.btn', (a) => a.getAttribute('href'));
      if (!/\/course\/adults\/start\/$/.test(first)) fail(`${tag}: the adult course card does not link the survey first (${first})`);
      await shot(page, `${label}-${lang}-course-index`);
      if (problems.length) fail(`${tag}: ${problems.slice(0, 4).join(' | ')}`);
      await ctx.close();
    }
  }
}

await browser.close(); srv.close();
console.log(bad ? `course browser: ${bad} problem(s)` : 'course browser: ok');
process.exit(bad ? 1 : 0);
