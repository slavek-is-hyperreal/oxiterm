// The hint ladders of a lesson (course plan v2, section 6). Pure state machines: no DOM, no storage, the clock is injected,
// so sites/test/course_check.mjs can test every unlock rule. lesson.js draws them.
//
// Two ladders that never unlock each other (the course must not pass itself):
//  - TaskLadder: H1 nudge, H2 concept reminder, H3 partial example, H4b reveal the solution. Driven by failed Checks and
//    Runs on the task and by time on the make step.
//  - DiagLadder: for a compiler diagnostic. Its learner sentence is always shown (H1 of that ladder), then its concept
//    card (H2), then H4a: show the exact edit and let the learner apply it. Driven only by the diagnostic repeating.
//    A fix never marks anything passed: the learner still has to press Check.

/** Every number below is a GUESS of the plan (no study gives unlock timings); tune them from the counters (slice 3). */
export const THRESHOLDS = {
  H2_CHECKS: 2,            // H2 needs H1 opened and this many failed Checks (distinct code)...
  H2_MS: 3 * 60 * 1000,    // ...or this long on the make step (guess)
  H3_CHECKS: 3,            // H3 needs H2 opened and this many failed Checks
  H4B_FAILS: 4,            // H4b needs H3 opened, this many failed Checks or differing Runs...
  H4B_MS_ADULT: 5 * 60 * 1000, // ...and this long on the step (adults)
  H4B_MS_KIDS: 3 * 60 * 1000,  // (children, guess)
  H4A_REPEATS: 2,          // H4a: the same diagnostic code appeared this many times (Run or Check presses), and its card was opened
};

export const RUNGS = ['h1', 'h2', 'h3', 'h4b'];

export class TaskLadder {
  constructor({ audience = 'adults', now = () => Date.now(), thresholds = THRESHOLDS } = {}) {
    this.audience = audience; this.now = now; this.t = thresholds;
    this.startedAt = null;       // first touch of the editor, a Run or a Check
    this.failedChecks = 0;       // failed Checks, counted once per distinct source text
    this.differingRuns = 0;      // Runs whose output differs from the expected output, once per distinct source text
    this.opened = { h1: false, h2: false, h3: false, h4b: false };
    this.lastFailedSrc = null; this.lastDiffSrc = null;
    this.passedChecks = false;
  }
  touch() { if (this.startedAt === null) this.startedAt = this.now(); }
  ms() { return this.startedAt === null ? 0 : this.now() - this.startedAt; }
  fails() { return this.failedChecks + this.differingRuns; }
  checkFailed(src) { this.touch(); if (src !== this.lastFailedSrc) { this.failedChecks++; this.lastFailedSrc = src; } }
  runDiffers(src) { this.touch(); if (src !== this.lastDiffSrc) { this.differingRuns++; this.lastDiffSrc = src; } }
  checkPassed() { this.touch(); this.passedChecks = true; }
  /** Which rungs may be opened now. */
  unlocked() {
    const t = this.t, o = this.opened;
    const h4ms = this.audience === 'kids' ? t.H4B_MS_KIDS : t.H4B_MS_ADULT;
    return {
      h1: this.failedChecks >= 1 || this.differingRuns >= 1,
      h2: o.h1 && (this.failedChecks >= t.H2_CHECKS || this.ms() >= t.H2_MS),
      h3: o.h2 && this.failedChecks >= t.H3_CHECKS,
      h4b: o.h3 && this.fails() >= t.H4B_FAILS && this.ms() >= h4ms,
    };
  }
  /** Open a rung if it is unlocked; returns whether it is open now. */
  open(rung) { if (this.opened[rung]) return true; if (!this.unlocked()[rung]) return false; this.opened[rung] = true; return true; }
  /** True after H4b was opened: the lesson counts as completed with the solution, never as completed on its own. */
  get solutionRevealed() { return this.opened.h4b; }
  snapshot() { return { fc: this.failedChecks, dr: this.differingRuns, o: this.opened, ms: this.ms(), ls: this.lastFailedSrc, ld: this.lastDiffSrc }; }
  restore(s) {
    if (!s || typeof s !== 'object') return;
    this.failedChecks = Number(s.fc) || 0; this.differingRuns = Number(s.dr) || 0;
    if (s.o) for (const r of RUNGS) this.opened[r] = !!s.o[r];
    this.startedAt = this.now() - (Number(s.ms) || 0);
    this.lastFailedSrc = typeof s.ls === 'string' ? s.ls : null; this.lastDiffSrc = typeof s.ld === 'string' ? s.ld : null;
  }
}

export class DiagLadder {
  constructor({ thresholds = THRESHOLDS } = {}) { this.t = thresholds; this.counts = {}; this.cards = {}; }
  /** One Run or Check press showed these diagnostic codes (each code counts once per press). */
  seen(codes) { for (const c of new Set(codes)) this.counts[c] = (this.counts[c] || 0) + 1; }
  openCard(code) { this.cards[code] = true; }
  cardOpen(code) { return !!this.cards[code]; }
  /** H4a: only for a code with a machine-applicable fix, repeated, with its card opened first. */
  fixUnlocked(code, hasFix) { return !!hasFix && (this.counts[code] || 0) >= this.t.H4A_REPEATS && !!this.cards[code]; }
  snapshot() { return { c: this.counts, k: this.cards }; }
  restore(s) { if (s && typeof s === 'object') { this.counts = { ...(s.c || {}) }; this.cards = { ...(s.k || {}) }; } }
}

/** Apply one machine-applicable fix (edits are { start, end, text } in characters of `src`) to the learner's text. Edits must
 *  not overlap. Returns the new text. */
export function applyFix(src, fix) {
  const edits = [...fix.edits].sort((a, b) => b.start - a.start);
  let out = src;
  for (const e of edits) out = out.slice(0, e.start) + e.text + out.slice(e.end);
  return out;
}

/** A readable description of a fix for H4a ("insert `;` after `pokaz("Czesc")`"): the exact edit, shown before it is applied. */
export function describeFix(src, fix) {
  return fix.edits.map((e) => {
    const lineStart = src.lastIndexOf('\n', e.start - 1) + 1;
    const lineEnd = (() => { const k = src.indexOf('\n', e.end); return k < 0 ? src.length : k; })();
    return { before: src.slice(lineStart, lineEnd), after: src.slice(lineStart, e.start) + e.text + src.slice(e.end, lineEnd) };
  });
}
