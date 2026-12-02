# OxiScript course plan v2: two courses (children, adults)

Status: draft plan, 2026-11-30. Inputs: `docs/research/teaching-programming.md` (cited as "R x.y"; evidence tags E1-E4 and FT/AB/MEM are defined there) and `docs/research/course-audit-8w2.md` (cited as "Audit"). Everything marked **(guess)** is my judgement, not backed by a source. Nothing here is implemented.

## 0. Owner decisions this plan implements

**Decided** (owner, up to 2026-11-30, and the follow-up answers of **2026-12-01**; marked "decided" throughout; everything marked guess is still open):

1. Two separate courses with different designs. Adults start with a placement survey; children do not.
2. Anonymous aggregate counters are allowed, with a notice, an opt-out (plus Global Privacy Control / Do-Not-Track), no personal data and nothing sent before the notice has been shown. **2026-12-01: the owner enables them on his own responsibility ("włącz je na moją odpowiedzialność"); the Cloudflare log check stays as a task of the telemetry slice but no longer blocks enabling.**
3. The "fix semicolon" button and the `==` hint exist, but only as the last rung of a hint ladder; the course must not pass itself. **2026-12-01: the learner types `;` from lesson one; no auto-insertion.**
4. The Polish courses use Polish identifiers and program output, ASCII only (`zycia`, never `życia`), and one glossary file drives translations. **2026-12-01: keywords and built-ins are NEVER translated and get no Polish "readings" (no "oddaj" for `return`): things proper to the language stay as in the language ("we do not want to be like COBOL"). Reading *operators and symbols* aloud (`===`, `&&`) stays as a learning aid, described as explanation, not translation of the language.**
5. **2026-12-01 (lead):** Polish ASCII identifiers in the Polish adult course too (one rule, glossary-driven, same as the children). The English course uses English identifiers. The "OxiScript in 10 minutes" page for programmers may use English identifiers in both languages.
6. **2026-12-01:** sessions with children: parental consent, no recordings, notes only (approved).

## 1. Principles carried over from the research (what every lesson obeys)

| # | Principle | Source |
|---|---|---|
| P1 | Read and trace before writing; every lesson has a predict step and a trace step. | R 2.3 (E3), R 2.4 |
| P2 | An explicit execution model (the variable table) is used in every trace. | R 1.1 (E1/E3) |
| P3 | Worked example with subgoal labels, then a faded example, then a short "make". | R 2.1, 2.2 (E2) |
| P4 | At most **4 new concepts per lesson** and one new symbol-family at a time **(guess for the number; the principle "one aspect changes at a time" is Hedy principle 3, R 4.3, E4)**. | R 2.1, R 4.3 |
| P5 | Each new symbol is taught with its spoken form and one "read it aloud" item. | R 4.2 (E4/E3) |
| P6 | Each lesson names the misconception it targets and contains an item whose natural wrong answer exposes it. | R 1.2 (E3) |
| P7 | Punctuation and type-system rules are deferred and then introduced one at a time (gradual strictness). | R 4.3, R 4.4, R 5.1 |
| P8 | Feedback names what was called, what the learner's code returned, the difference, and one next step. | R 6.2 (E1, MEM), R 6.1 (mixed evidence: measure it) |
| P9 | Every example is something the learner could care about. | R 3.1, R 4.1 |
| P10 | The course never needs the learner to fail first on a syntax rule. Short "try it first" is allowed for adults only. | R 2.6 |
| P11 | **No silent lies.** A simplification may leave details out but must never quietly teach something false: it is named as a simplification where it appears ("the course page does this for you", "for now", "the full version comes in lesson X"), and a later lesson unwraps it. Examples: `show`/`pokaz` is a course helper, not a language built-in; the page supplies the scaffolding around `main`; integer-only kids lessons; Pong without input. Every course and lesson agent brief includes this rule. | Owner 2026-12-02 (advice of a teacher) |

## 2. Two courses: who they are for

### 2.1 Child course: "Kurs dla młodych" (working name)

* **Target age band: 11-14, grades about V/VI to VIII (age band is now argued against the Polish curriculum; the 2026-12-01 owner question "when does school introduce programming").** What I verified on the official page `https://zpe.gov.pl/podstawa-programowa/szkola-podstawowa/informatyka` (page headed "rok szkolny 2025/2026", i.e. the current text, regulation not named on the page): **klasy IV-VI**, dział II: the learner "projektuje, tworzy i zapisuje w wizualnym języku programowania" (II.1) simple algorithms with sequential, conditional and iterative commands (II.1a) and a simple program controlling a robot or an object on screen (II.1b); in the implementation conditions: "stawiane są pierwsze kroki w tekstowym języku programowania". **Klasy VII-VIII**: the learner "projektuje, tworzy i testuje programy"; programs use input/output, arithmetic and logical expressions and conditional instructions (II.1), and basic algorithms (I.2); the page does not name the language, so *that it is a text language in VII-VIII is my inference, not the text*. **Klasy I-III** are not on that page (not verified by me; the lead's note says simple command sequences in visual tools). **The new core curriculum** (Dz.U. 2026 poz. 378, in force from 1 September 2026 in grade IV, later grades in later years) keeps algorithms and programming and adds AI, data processing and cybersecurity: I could confirm this only from IBE training material and press via search snippets, **not from the regulation text; treat as unverified** (`https://www.ibe.edu.pl/files/Reforma26/Materialy_szkoleniowe/_nowa%20pp_%20materialy%20szkoleniowe_informatyka.pdf`). The lead also reports that `<`/`>` are met in grade IV (publisher plan "Matematyka z plusem"; **I did not verify this**); negative integers are a klasy IV-VI item taught in klasa VI (official maths page, R 3.3, verified).
  * **Conclusion (decided as the working band, 2026-12-01; the reasoning is mine):** our course is a **text** course. School gives visual programming (Scratch-like: sequence, loops, conditions) in IV-VI, and text programming with logic expressions in VII-VIII. So the course fits as a **bridge from Scratch to a text language, for grade VI-VIII (about 12-14), possible from V (11) for a child who already did Scratch**. The Hedy target (about 11, formal-operational reasoning, R 3.2, FT) agrees with the lower bound.
  * **Grade each kids level assumes (guess, to be checked with a teacher):** K1 (variables, order, trace): end of V, a child who has used Scratch variables. K2 (`bool`, comparisons, `if`): VI. `<=`/`>=` in K2.5: VI-VII (inequalities as a topic come in VII-VIII, `≤` appears earlier as notation). K3 (loops, counters, `%`): VI-VII (remainder is klasa IV). K4 (functions, mini project): VII. K5 (lists, `f64`, the dot vs comma): VII-VIII. Negative numbers are never needed in the kids course (K2.4 uses none).
  * **9-10-year-olds are not targeted**, for three reasons: the school itself uses visual tools for them (IV-VI), so a text-only course is the wrong medium (R 3.4 block-based gave better introductory outcomes); productive-failure and exploration benefits are weaker in primary school (R 2.6, E1); and our output is text only with no visual reward (R 3.1). A parent may still try K1 with a younger child; that is not a design goal.
* Maths assumed (official core curriculum, klasy IV-VIII, R 3.3): natural numbers and comparing them, division with remainder (klasa IV). **Not assumed:** negative numbers (klasa VI), `<=`/`>=` as active knowledge (inequalities are a klasy VII-VIII topic; `≤` appears as notation earlier), decimals with a *comma* (klasy IV-V) and therefore `2.5` with a dot.
* Reading: short sentences (PL prose is already about 5-9 words per sentence, Audit); at most 6 prose lines before an interaction (guess).
* Context: a small text game world (lives, points, a robot, a riddle bot, a shop). Output stays text; a drawing or a canvas host is a possible later addition and is **not planned here**.
* No survey. Start is fixed (K1.1). A child can always jump with a visible map, but the map shows "done / next", not a placement result.
* Failure-first: none. Worked example first, always (R 2.6).

### 2.2 Adult course: "Kurs dla dorosłych"

* Learner: never programmed, or programmed a little, or programs in another language and wants OxiScript. School maths assumed but **symbols are still taught with spoken forms** because the audit shows adults also meet `===`, `&&`, `||` for the first time (Audit 0.3; R 1.2).
* Faster pace than the child course, more text per page, generics and `Result` allowed (but later than today, Audit problem 5).
* Short "try first" investigations allowed (R 2.6: benefit holds for secondary and undergraduate learners; evidence is from maths and science, not programming).
* Context: money, dates, lists, text, small data; tasks someone might want automated (R 4.1).
* Honest expectation: the only adult comparison of a gradual language I found showed no performance gain, only appreciation (R 4.3, AB). Our adult goal is lower dropout and less frustration, not higher scores. **We measure dropout, not scores** (section 9).

### 2.3 Why not "one engine, two skins" (the earlier recommendation)

The owner decided on two courses. The engine and the lesson file format are shared (section 8) so this does not double the infrastructure, but sequence, tasks, pace, and level of strictness are authored separately. Cost of this decision (**guess**): roughly 1.6x the lesson-writing effort, because Parsons, trace and predict items cannot be reused between audiences.

## 3. The adult placement survey

Purpose: route the learner to a starting lesson. It is **routing, not an aptitude test**: the "camel" aptitude claim did not survive (R 1.3), and self-assessments are known to be unreliable (**guess; no source read**), so the survey mixes 5 self-report items with 7 tiny diagnostic items that show real code.

* Takes about 4 minutes (guess). Skippable ("start from the beginning"). The result is shown as a recommendation the learner can override; the full lesson map is always visible.
* Stored only in the browser (`localStorage`, wrapped in try/catch because it may be unavailable). Never sent. Only an aggregate counter `route_chosen` is allowed by the telemetry (section 7).

| # | Item | Type | What it tells us |
|---|---|---|---|
| S1 | "Have you written code before?" none / a little / I work in another language | self-report | route A (never), B (a little), C (knows a language) |
| S2 | "Which of these can you read aloud: `<`, `>`, `<=`, `>=`, `!==`, `&&`, `||`, `!`, `%`?" (checkboxes; shows each next to a number-line or fact) | self-report + each shown with a one-line example | which symbols need teaching (feeds lesson W3 content: only the unticked ones get the full treatment) |
| S3 | Predict: `let a = 1; let b = a; a = 5;` what is `b`? | diagnostic | variable model (R 1.2) |
| S4 | Predict: `lives = lives - 1` is it possible that `lives` equals `lives - 1`? | diagnostic | assignment as equation (R 1.2) |
| S5 | Predict: `3 < 5 && 5 < 4` | diagnostic | boolean operators (Grover and Basu, R 1.2) |
| S6 | Predict the output of a 4-line loop (`for ... range(1, 4)`) | diagnostic | loop and half-open range |
| S7 | Predict: `7 / 2` and `7 % 2` | diagnostic | integer division and remainder |
| S8 | "Which of these is the same as `if (x > 3) { ... } else { ... }`?" (read, no write) | diagnostic | reading control flow |
| S9 | "What is a function?" pick the best of four (return vs print distinction) | diagnostic | functions (R 1.2) |
| S10 | Type this word: `` ` `` `{` `}` `|` `&` `%` in a box (shows if the keyboard layout is a barrier) | typing | keyboard |
| S11 | Reading level: "Do you read English code words (`return`, `function`) comfortably?" | self-report | whether to show Polish glosses |
| S12 | "Would you like to see every new symbol read aloud?" | preference | spoken-form panel on/off by default |

Routing (guess, to be tuned from route counters and from the feedback in section 10):

| Score | Route |
|---|---|
| S1 "none" or S3/S4/S5 wrong | **A0 warm-up** (5 short lessons) then A1 |
| S1 "a little" and S3-S5 right, S6 or S7 wrong | start at **A1.1** (decisions and loops) with an offer of A0.2 |
| S1 "knows a language" and S3-S9 right | **A-fast**: a 2-page "OxiScript for programmers" (`docs/oxiscript/differences-from-ts.md` is the source), then A4 numbers and types |
| S2 shows unticked symbols | those symbols appear in the A0/A1 lessons as full lessons; the ticked ones as a recap box |

## 4. Gradual strictness (Hedy-like, but one language)

Evidence: Hedy removes syntax at first and adds it back one element per level, defers brackets and colons, puts `=`/`==` last (R 4.3, FT, E3/E4); novices fail on syntax first (R 4.3); C-style syntax gave no advantage over random keywords (R 4.4, E2). This is **one language and one checker**; what changes is what the *page* hides, auto-applies or teaches. Levels apply to both courses; the child course stays on lower levels longer.

| Level | Page behaviour | Learner types | Switches on when |
|---|---|---|---|
| **S0** | The page wraps the learner's lines in the generated `main` and hides `import`, `export`, `main`, `Log`, `log.write(2, ...)` (the learner uses a Polish `pokaz(...)` line, translated by the page); the learner types `;` from the first lesson, with the learner-sentence-first diagnostic and the hint ladder (section 6). **Decided 2026-12-01: no auto-insertion; the learner types `;` from lesson one.** Warnings are suppressed. Only `i32`, `string`, `bool`. | statements, `let`, `=`, `pokaz` | start of both courses (adult route A0, child K1) |
| **S1** | Scaffold still hidden. A missing `;` produces a learner sentence first; a fix is offered only as the last hint rung (section 6). `==` gives the explanation of `===` with its spoken form; the fix is again the last rung. | + `;`, `const`, templates, comparisons, `if`, `for` | child K2.1; adult A1.2 |
| **S2** | Scaffold shown once, explained ("the stage the program plays on"), then learner may edit it. Function signatures with types are typed. Warnings on. | + `function`, parameters, `: type`, `return`, `import` | child K4.1; adult A2.1 |
| **S3** | Full checker output including codes (`OXS-E....` shown with a link). All number types, `as`, `Result`, generics, `T \| null`. | everything in the core language | child K5 (partly); adult A4 onwards |
| **S4** | Everything, including `struct`, `class`, `union`, `law`. | + data types | adult A5+, child after the course |

Specific teaching uses of strictness (carried from the audit D5):
* `;` is taught from the first lesson as "where one instruction ends", with the last-resort fix only at the end of the ladder. Hedy defers punctuation (principle 4, R 4.3); deferring it here would have meant auto-insertion, which the owner rejected (2026-12-01).
* `===` is the only equality form, read "is equal to"; `=` is read "becomes". `==` is never taught, only caught (the existing `OXS-E0005`), with a message that uses the spoken forms.
* Types: S0-S2 use exactly one number type, `i32`. `f64`, `as` and `toFixed` get a lesson of their own at S3 (R 5.1, E3).
* Exhaustive `switch` is used as a *good* surprise after the learner has written their first `switch` (R 4.3 spirit; no direct evidence).

**Technical caveat (guess; needs a spike):** hiding the scaffold means composing `main` around the learner's code. `compose()` today leaves the learner's text unchanged so line numbers stay valid (`grader.mjs`). The simplest way to keep line numbers is to prepend the generated header on the **same first line** as the learner's first line (line count unchanged, column on line 1 shifted); a pre-processor that rewrites `pokaz(` to `log.write(2, ` must be column-preserving or must keep a column map. Spike before committing to this design (slice 0).

## 5. Lesson format (shared by both courses)

### 5.1 The nine steps (PRIMM extended; R 2.2-2.5)

Every lesson is a sequence of **steps**, each step a typed item. Not every lesson has every step but the order is fixed:

1. **Goal**: one sentence of "what you will be able to do" (R 4.1).
2. **Predict**: 2-3 items, answer revealed after the learner commits; at least one is a **misconception probe** (the natural wrong answer maps to a message). *(PRIMM P, R 2.4.)*
3. **Run**: the learner runs the shown program and compares with the prediction.
4. **Investigate / Trace**: fill the **variable table** (one row per line executed; old values crossed out), or answer "what does this line do". One item is **read aloud** (a line shown with its spoken text; the learner picks the matching reading). *(R 1.1, 4.2.)*
5. **Worked example with subgoal labels**: 2-4 labelled steps in the code (as comment lines named by purpose, e.g. `// zadanie 1: licznik na zero`). *(R 2.2.)*
6. **Faded example**: the same plan with one step missing, then two.
7. **Arrange (Parsons)**: reorder shuffled lines, at most 1 distractor, plan structure only. *(R 2.5, PRIDAM idea.)*
8. **Modify**: change a working program so the visible output changes.
9. **Make**: write one function from a short spec, with the hint ladder (section 6).

### 5.2 Per-lesson budget and metadata (front matter)

```
id, course, level, strictness: S0..S4
goal: one sentence
requires: [lesson ids]            # prerequisites, shown on the map
concepts: [glossary ids]          # max 4, enforced by the build
symbols: [glossary ids]           # each gets a spoken form and a read-aloud item
misconceptions: [ids]             # each maps to a probe item and to failing-check tags
steps: [...]                      # typed items (predict | trace | readaloud | worked | faded | parsons | modify | make)
checks: per check: name, subgoal label, misconception tag(s), message ids
signatures: expected function signatures (for the "missing function" message)
hints: per make-task, the four rungs (section 6)
```

**Counting rule (guess):** at most **4 concepts** and at most **3 new symbols** per lesson (`<`, `>`, `===`, `&&`, `%` each count as one symbol; a keyword like `if` is a concept). Six comparison signs in one lesson would break the rule, so they are spread over lessons. The build **fails** if a lesson lists more than 4 concepts or 3 symbols, if a symbol has no spoken form in every shipped language, if an `.oxs` file contains a non-ASCII character, or if a referenced glossary id is missing. (Guess: enforcing the "max 4" mechanically is the cheapest way to stop overload creeping back; the audit found 12-20 in lessons 0.1 and 0.3.)

### 5.3 Check feedback style (replaces today's messages)

Format of every failing check, in order: **(1)** what was called, with the arguments (`sumTo(4)`); **(2)** what your function gave; **(3)** what was expected; **(4)** the difference in plain words if a misconception tag matched; **(5)** one next step, not a rule recital. Example (PL: prose uses normal Polish with diacritics; only identifiers, output strings and comments inside `.oxs` are ASCII):

> Dla `wejscie = 4` program wypisał 6, a powinien 10. Wygląda na to, że pętla kończy się o jeden krok za wcześnie: koniec zakresu `range` nie wchodzi do pętli. Sprawdź, do której liczby liczy `range(1, n)`.

Tone rules: never "wrong"; show "checks passed n of m" and name the next unmet **subgoal** (R 2.2); mention the line when known. Whether better message wording helps *our* learners is unknown (R 6.1: mixed published results), so section 9 tests it.

## 6. The hint ladder (last resort at the end)

Evidence: guided instruction helps novices, but the course must not pass itself (owner). I found no study that specifies unlock timing, so the rules below are a **design (guess)** to be tuned from the counters (section 9).

| Rung | Content | Unlocks when | What it must not do |
|---|---|---|---|
| **H1 Nudge** | One question aimed at the likely misconception ("What does `total` hold after the first round?"). | After the first failed Check **or** a Run whose output differs from the expected shown output. | No code. |
| **H2 Concept reminder** | The relevant lesson paragraph, and the **plan name** (counter, accumulator, filter) with its subgoal list. | After H1 has been opened **and** a second failed Check (not the same run twice), **or** 3 minutes on the make-step (guess). | No code for this task. |
| **H3 Partial example** | The faded example of the same plan on **different data** (not this task's answer), with gaps. | After H2 opened and a third failed Check. | Not the answer for this task. |
| **H4a Fix button (syntax class only)** | For diagnostics with a machine-applicable fix (`;` missing, `==`): the page **shows the exact edit**, then an "apply" button. The learner must press Run or Check afterwards (the fix never marks the lesson passed). | The same diagnostic code appeared **twice**, and H1 (the diagnostic's own sentence) and H2 (its concept card: "a semicolon ends an instruction", "`===` is read is equal to") have been opened. | Never applied silently. Never for logic errors (it does not exist for them). |
| **H4b Reveal solution** | The full solution, with a note "typing it yourself is what teaches" (text exists today). | After H3 opened, **at least 4 failed Checks or Runs on this task**, and **at least 5 minutes** on the step (child: 3 minutes; guess). The lesson is then recorded as `completed_with_solution` (a different counter from `completed`). | No "you passed" screen; the next lesson stays open (we do not lock learners out) but the map marks the lesson "open again later". |

Authoring rule: every make-task needs all four content rungs written by a human and checked by CI (the partial example must compile; the nudge must name a misconception id from the lesson's list). The H3 example must not equal the solution of the task: CI compares them.

## 7. Telemetry: anonymous aggregate counters

### 7.1 What is collected, exactly

| Counter name | Meaning | Dimensions (the only ones) |
|---|---|---|
| `lesson_open` | the lesson page was loaded (once per page load) | course, lesson id, language, UTC day |
| `lesson_complete` | all checks passed, no solution revealed | same |
| `lesson_complete_with_solution` | passed after H4b | same |
| `attempts_bucket` | number of Check presses in this page load at completion: 1, 2, 3-5, 6-10, 11+ | same + bucket |
| `check_fail` | a named check failed (at most one count per check per page load) | same + check name |
| `diag_code` | a compiler diagnostic code appeared (at most one count per code per page load) | same + `OXS-E....` code |
| `trap_code` | a run stopped with a trap (at most once per code per page load) | same + trap code |
| `hint_rung` | a hint rung was opened (once per rung per page load) | same + rung id |
| `predict_answer` | which option of a predict item was chosen (the first choice only) | same + item id + option index |
| `variant` | which message-wording variant was shown (only for the A/B test of 9.1; one value per page load) | same + variant id |
| `confused_click` | the "I am confused here" button on a step | same + step id |
| `route_chosen` | adult survey result | route id only, no answers |
| `time_bucket` | time on the lesson page at leaving: <2, 2-5, 5-10, 10-20, 20+ minutes | same |

### 7.2 What is **not** collected

**Two local flags** are stored in the learner's own browser (`localStorage`, in try/catch): `notice seen` and `telemetry off`; they are booleans, never sent anywhere, and carry no identifier. If storage is unavailable (private window, blocked), the page sends only if the notice was shown **during this very page load**. Beyond those two flags: no IP address handling by our code, no cookies, no `localStorage` identifiers, no user agent, no referrer, no timestamps finer than a UTC day, no code the learner typed, no free text, no survey answers, no identifier of any kind that is shared between two events or two page loads. We cannot count unique learners or follow one person across lessons; that is deliberate. **Consequence:** a per-person funnel is impossible; the substitutes are ratios of counters per lesson (complete / open) and the attempts histogram, with `check_fail` capped at once per page load so that one stuck learner cannot dominate.

### 7.3 How it is stored and sent

* On the page: events are kept **in memory only** (not in `localStorage`), accumulated per page load and sent once when the page is closed or hidden (`navigator.sendBeacon`) as one small JSON of counters. Closing the tab discards nothing but the browser may drop the last beacon; we accept a small undercount (guess: a few percent).
* Not sent until the notice (7.4) **has been shown** (flag, or shown in this page load); the first page load shows it before any send. If the learner opted out (or the browser sends the **Global Privacy Control** or Do-Not-Track signal; our choice, guess), the in-memory counters are discarded and nothing is sent.
* Server side: one Cloudflare Worker endpoint that increments rows `(day, course, lesson, counter, key) -> n` in a small database (D1 or KV; atomic increment preferred, so D1 **(guess)**). It stores no request data: no logging of the request body or headers by our code. Cloudflare as the network provider necessarily sees the connection (IP) while delivering it, as for any page on the site; we do not receive or store it. **Task of the telemetry slice (decided 2026-12-01: no longer a blocker, the owner enables the counters on his own responsibility): check this sentence against Cloudflare's actual logging settings. For the record: no legal review was done and children's-data rules (age of consent) have not been examined; that risk is the owner's.**
* Abuse: rate limit and a maximum counter size per request; unknown counter names are ignored. Counters can be inflated by a hostile client (guess: acceptable, the data is for steering lessons, not for decisions with consequences).
* Deploy: the endpoint and its database binding are created by the lead via wrangler as for the other sites; **no tokens in the repo**.

### 7.4 Notice text (proposal)

**PL:**
> **Anonimowe liczniki.** Ta strona liczy anonimowo, co dzieje się w lekcjach: ile razy lekcję otwarto i ukończono, które testy się nie udały, jakie kody błędów się pojawiły i które podpowiedzi otwarto. Nie zapisujemy tego, co piszesz, Twoich odpowiedzi, adresu IP, ciasteczek ani żadnego numeru, który łączyłby wizyty z Tobą; przechowujemy tylko sumy na dzień. Dane służą do poprawiania lekcji. Zanim zobaczysz tę informację, nic nie jest wysyłane, a pierwsze wysłanie następuje dopiero po zamknięciu strony, więc przez całą wizytę możesz wyłączyć liczniki. [Rozumiem] [Wyłącz liczniki]. Wybór możesz zmienić w stopce w każdej chwili.

**EN:**
> **Anonymous counters.** This site counts, anonymously, what happens in the lessons: how often a lesson is opened and finished, which checks fail, which error codes appear and which hints are opened. We do not store what you type, your answers, your IP address, cookies, or any number that could link visits to you; we only keep totals per day. The totals are used to improve the lessons. Nothing is sent before you have seen this notice, and the first send happens only when you close the page, so you can switch the counters off at any time during your visit. [Got it] [Turn counters off]. You can change this in the footer at any time.

(UI text for children: shorter version, same content, reviewed by the owner; the claim "we do not store your IP address" is only to be used once 7.3 is verified.)

### 7.5 How counters feed lesson revisions

A script `sites/tools/course_stats.mjs` (to be written) reads the counters and prints a per-lesson table. Rules, **all thresholds guesses**, applied only when a lesson has at least 30 `lesson_open` in the period:

| Signal | Threshold | Action |
|---|---|---|
| `lesson_complete / lesson_open` | below 60% | split the lesson or reduce concepts; look at the last step reached |
| a single `check_fail` in over half of completions with attempts 6+ | | add a misconception message and a nudge for that check |
| `hint_rung` H4b over 25% of completions | | task too hard or hints too weak: rewrite H2/H3 |
| a `diag_code` in over 30% of loads | | add a pre-teaching card or change the S-level at which that rule switches on |
| `predict_answer` with a wrong option over 40% | | the lesson works as intended for that misconception; check that the lesson then teaches it |
| `confused_click` hot spot on one step | | rewrite that step first |
| `lesson_complete_with_solution` rising | | tighten or loosen the H4b unlock rule |

Every change is logged in `docs/course/revisions.md` with the counter values that triggered it and re-measured after the next period.

## 8. Shared infrastructure versus course-specific parts

### 8.1 File layout (proposal) under `sites/course/`

```
sites/course/
  glossary.json           # one source of truth (section 8.2); at the course root, the path the owner suggested
  shared/
    grader.mjs            # compose, verdict, feedback formatter (changed, section 8.3)
    checkkit.oxs          # helper functions for checks: show f64, show arrays, hoisted imports
    steps.js              # step engine: predict, trace, readaloud, parsons, faded
    hints.js              # hint ladder state and unlock rules (section 6)
    telemetry.js          # section 7 (the only file that may call the counters endpoint)
    messages/<lang>.json  # feedback sentences keyed by misconception id
    template/             # lesson page template (pages.mjs part)
  children/
    course.json           # levels, lesson ids, map
    K1-reading/01-lines/{lesson.md, starter.oxs, solution.oxs, checks.oxs, hints.json, wrong/*.oxs}
    ...
  adults/
    course.json, survey.json
    A0-warmup/...
  legacy/                 # current zero/apprentice/craftsman kept live until replaced; redirects later
```

Existing `lessons.mjs`/`pages.mjs`/`md.mjs` are extended, not rewritten (guess: the per-lesson build already loads `en.md`, `pl.md`, `starter`, `solution`, `checks`). `lesson.md` per language moves to `lesson.<lang>.md` as today.

### 8.2 The glossary (decision 4)

One file, `sites/course/glossary.json`. Every identifier used in `.oxs` and every program output string comes from it; lesson texts and code reference ids.

```json
{
  "meta": { "asciiOnlyKinds": ["ident", "output"] },
  "terms": {
    "lives":   { "kind": "ident",  "pl": "zycia",   "en": "lives" },
    "msgLives": { "kind": "output", "pl": "Zostalo zyc: ", "en": "Lives left: " },
    "variable": { "kind": "word",  "pl": "zmienna", "en": "variable", "gloss": { "pl": "...", "en": "..." } }
  },
  "symbols": {
    "===": { "pl": "jest równe", "en": "is equal to" },
    "!==": { "pl": "nie jest równe", "en": "is not equal to" },
    "=":   { "pl": "staje się", "en": "becomes" },
    "&&":  { "pl": "i jednocześnie", "en": "and" },
    "||":  { "pl": "lub (jedno z dwojga albo oba)", "en": "or (either, or both)" },
    "!":   { "pl": "nieprawda, że", "en": "not" },
    "%":   { "pl": "reszta z dzielenia", "en": "remainder of" },
    "<=":  { "pl": "mniejsze lub równe", "en": "less than or equal to" }
  }
}
```

Rules:
* In lesson files: `{{id}}` inserts the term in the lesson's language (in prose and in code), `{{say:===}}` inserts the spoken reading, `{{ps:===}}` the read-aloud item.
* Build-time substitution produces one `.oxs` per language; the **CI test fails on any non-ASCII byte in a generated `.oxs` (identifiers, output strings, comments), on a substituted identifier that is not a valid OxiScript identifier, is a keyword, or is not unique within its language**, on a missing language entry, on a term used but not defined and on a term defined but unused (translation is then mechanical: add a column, run the check).
* **Decided 2026-12-01:** keywords and built-ins (`function`, `return`, `if`, `for`, `range`, `Result`, `repeat`, ...) are never translated and never given Polish equivalents in the glossary. The glossary's `symbols` section holds only *explanations for reading operators aloud* (`===` "jest równe", `&&` "i jednocześnie"), a learning aid in the spirit of R 4.2, not a translation of the language. Reading aloud of keywords is the English word itself. (Superseded guess: an earlier draft proposed `oddaj` for `return`; the owner rejected it.)
* Polish ASCII is ugly in output text (`Zostalo zyc`). Decision is the owner's; it is applied to **code and program output only**; prose around it uses normal Polish.
* **Decided 2026-12-01 (lead):** the rule is one for all PL courses: identifiers and program output are Polish ASCII from the glossary, in the kids and the adult course. The English course uses English identifiers from the same glossary. The "OxiScript in 10 minutes" page for programmers may use English identifiers in both site languages (it is not glossary-driven).
* Open guess: the compile target treats identifiers as ASCII-only by this convention, not by language rule; non-ASCII identifiers may be legal in OxiScript, but that is irrelevant here.
* Other languages later: add a column; the symbol explanations need a native speaker (guess; machine translation is risky).

### 8.3 Grader changes needed

| # | Change | Why | Source |
|---|---|---|---|
| G1 | **Hoist and dedupe imports from `checks.oxs`.** `compose()` appends the checks after the learner's code, so an `import` in the checks lands mid-module and in lesson 0.2 duplicates the starter's `import { toFixed }`. Hoist check imports to the top **on the first line of the learner's source** (so the line count is unchanged), skipping names already imported by the learner. `compose` already special-cases `host:log`. **Untested: verify with `oxi check` that duplicate and mid-module imports fail, and that a prepended same-line import compiles.** | Audit D4 | `grader.mjs` read |
| G2 | **`checkkit.oxs`**: helpers `showF64(x)`, `showList(xs)`, `showBool(b)` so every failing check shows the learner's value, including `f64` (not printable in a template today: `trap_unreachable`) and arrays (only the length is shown today). | Audit problem 9 | R 6.2 |
| G3 | **Misconception tags**: a check returns `"[tag:off_by_one] ..."`; the grader strips the tag and looks up the message sentence by language (`messages/<lang>.json`); no tag means the plain "called / gave / expected" message. | map failures to misconceptions | R 6.3 |
| G4 | **Signature-aware "missing function" message**: front matter lists the expected signatures; the grader greps the learner's source and says "I looked for `sumuj_do(n: i32): i32` and did not find it", instead of `needsFn`. | Audit problem 9 | R 6.2 |
| G5 | **Step engine** for non-wasm items: `predict`, `trace` (a table the page checks by simulating the shown program in the browser with the real runner, **or** by a stored answer: spike), `readaloud`, `parsons`. Parsons grading is order comparison plus an optional run. | PRIMM and Parsons | R 2.4, 2.5 |
| G6 | **Hint ladder engine** (section 6) with per-task state kept in memory and in `localStorage` (try/catch, per-viewer convenience only). | owner decision 3 | |
| G7 | **S0 wrapper**: compose `main` around the learner's lines, column-preserving `pokaz` rewriting, machine-applicable fixes returned in the diagnostics JSON, used for H4a only (the playground already offers "Apply fix", `sites/i18n/en.json` `apply`, but `lesson.js` does not render fixes: **new code**). | gradual strictness | R 4.3 |
| G8 | **Fix rendering in `showDiagnostics`** (`lesson.js`), gated by the hint ladder H4a. | owner decision 3 | |
| G9 | **Diagnostics wording**: keep the code (`OXS-E0004`), put a learner sentence first, then the code link; per-code beginner sentences stored in `messages/<lang>.json` and keyed by code. | R 6.1 (mixed evidence; test) | |
| G10 | **Wrong-plan fixtures**: `wrong/*.oxs` per lesson, e.g. a `sumTo` that uses `range(1, n)`. CI runs each through the grader and asserts the **expected tag** fires. This is the "misconception detector" test. | keeps messages honest | R 6.3 |
| G11 | **Glossary build step** and CI (section 8.2). | decision 4 | |
| G12 | **Telemetry module** and CI test that it makes **no network call** before the notice has been shown and none when opted out. | decision 2 | |
| G14 | **Output-based checks for lessons without functions (S0/S1).** `compose()` renames the learner's `main` and never runs it, and every check calls a learner function. For K1-K3 and A0-A1 the grader instead runs the wrapped program and compares the log lines with the expected lines; for tasks that need inputs the learner edits a marked line such as `let wejscie = 4; // wejscie` and the grader reruns the program with other values by replacing that one line textually. Functions and `return` stay in K4.1 / A2.1. | the current checks assume functions; at S0 there are none | `grader.mjs` read |
| G13 | **All code blocks in lesson prose compile** (already required for repo docs; extend to the course pages) and **every partial example (H3) compiles**. | | |

## 9. What we measure and how we validate

### 9.1 Counters
As in section 7. Questions the counters answer: where learners stall; which diagnostic codes hurt (R 4.3: syntax first); whether predict items expose the targeted misconception (R 1.2); whether the hint ladder is used as intended; whether message wording changes outcomes (A/B by lesson variant chosen at random per page load, **only** for the message wording, logged as `variant` in the counters; R 6.1 says published results conflict, so we test ours).

### 9.2 Real learners (the part counters cannot do)
* **The owner is the first tester.** He is learning from the course himself; his feedback is the first test. His own profile (`creator_persona.md`) says he is product-minded and not yet familiar with runtime internals, so he is closer to a novice reader than a typical developer and his confusion is a meaningful first signal. One person is still not a sample of novices, and months of exposure to the project's vocabulary make him less naive than a newcomer (**guess**), so the think-aloud sessions below remain necessary. He logs stuck points in one file per lesson, using the same "I am confused here" mechanism (the page records that click as an aggregate count; he adds the sentence in the file).
* **Think-aloud sessions** (the main source of misconceptions in the literature, R 1.2): 3 adult true beginners and 2-3 children aged 11-14, 30 minutes each, one lesson slice, the observer does not help (**guess for the numbers**; Nielsen-style small-sample practice, no source read). Children only with a parent's consent and a parent present; recordings are not stored beyond notes (**guess**; ask the owner).
* Slice acceptance (**guess**): a novice can finish the slice with at most one hint-ladder H3 per lesson and says in their own words what a variable and a `bool` are.
* Delayed check: one week later, 3 items (trace a 3-line program, read `&&`, write a one-line function). Done by the person, not by telemetry.

## 10. The child course: sequence

Strictness in brackets. "New" counts concepts (max 4). Trace = variable table activity. Every lesson also has Predict, Run, Modify, and Make as in 5.1; Parsons is listed where it matters. Hint ladder: section 6 (content authored per task). Feedback: section 5.3.

| Id | Lesson (goal) | Requires | New (max 4) | Trace and predict | Misconception targeted | Parsons / faded | Make and checks |
|---|---|---|---|---|---|---|---|
| **K1.1** | Lines run one after another: change what a program says | none | program, instruction, `pokaz`, order of lines | predict the output of 3 lines; trace = pointer moves down | "all lines happen at once" / computer understands intent (R 1.2) | Parsons: put 4 lines of a greeting in order | write 2 lines; **output check** (G14) |
| **K1.2** | A name remembers a value (`let`) | K1.1 | variable, `let`, value, text quotes | first **variable table**; predict | variable = "the first value stays", box with history (R 1.4) | faded: one value missing | make a program that prints name and age; check: output |
| **K1.3** | `=` means "becomes" | K1.2 | assignment, `=` (read "becomes"), old value is gone | trace table with crossed-out values; predict `b` after `a = 5` | assignment as equation, `b` follows `a` (R 1.2: assignment direction) | Parsons: lines of a counter in order | `lives = lives - 1` task; checks show values |
| **K1.4** | Text with values inside | K1.3 | template, `${}`, backtick key (picture of the keyboard) | predict the template output | quotes vs name: `"zycia"` vs `zycia` | faded: template with a gap | message with a number; check |
| **K1.5** | Numbers: add, subtract, multiply, divide with remainder | K1.3 | `+ - *`, `/` as whole-number division, `%` (read "remainder of") | predict `7 / 2` and `7 % 2` with sweets-sharing picture | `7 / 2` is 3.5 | Parsons: share-the-sweets steps | task: how many boxes, how many left; checks show value |
| **K2.1** (S1) | Yes or no: `true`/`false` and comparisons `<` `>` `===` | K1.5 | `true`/`false` (`bool`), comparison; 3 symbols | read-aloud: each sign; predict 6 comparisons on a number line; **no `<=`** | `=` vs `===`; comparing text and numbers | Parsons: none | (no functions yet) print the result of 3 given comparisons; **output check** |
| **K2.2** | `if` and `else` | K2.1 | `if`, `else`, block `{ }`; 1 symbol (`!==`, "is not equal") | trace which block runs for 3 inputs | `if` condition re-checked while the block runs; both blocks run | faded: else missing | task: lives trap on an input line; **output check**, both branches (edge input shown) |
| **K2.3** | And, or, not with real facts | K2.2 | `&&`, `\|\|`, `!` | truth table from **real facts** (rain, umbrella); predict 4 combos | everyday "or" is exclusive; "and" of two means either (R 1.2: Boolean operators) | Parsons: build the rule line for a ticket price | task: can the player enter? (`wiek`, `bilet` as input lines); **output check** lists which combination failed |
| **K2.4** | `else if` chains | K2.3 | `else if`, order of tests | trace three-way grade | all branches run; later `else if` ignored incorrectly | faded: middle branch missing | print "dodatnie"/"zero" for `let liczba = 7; // wejscie`; **output check** with 3 inputs, **no negatives** |
| **K2.5** | `<=` and `>=` | K2.4 | `<=`, `>=` (read "at most", "at least") | number-line picture; predict boundary values | `<` vs `<=` boundary (off-by-one) | Parsons: boundary rule | task: price band with included ends |
| **K3.1** (S1) | Repeat: `for` and `range` | K2.2 | `for`, `range(a, b)`, loop variable | trace table with `i` per round; predict the output | `range` end is excluded; the loop variable keeps one value | Parsons: countdown | print the 1..5 lines; check output |
| **K3.2** | Loops that add up | K3.1, K1.3 | accumulator, start value 0 | trace `total` per round | forgetting to start at 0; resetting inside the loop | faded accumulator, subgoal labels | print the sum for `let n = 4; // wejscie`; **output check**; wrong-plan fixture `range(1, n)` run on the same input |
| **K3.3** | Loops that count | K3.1, K2.2 | counter, loop + `if` | trace counter with condition | counting every round; wrong placement of the counter | faded; plan name "counter" | print how many even numbers up to `n`; **output check** |
| **K3.4** | A small game round | K3.1-3.3, K2.3 | none new; integration | trace a given 10-line game | composition (Rainfall-type, R 2.7) | PRIDAM-style Arrange step | task: lives and points game |
| **K4.1** (S2) | Functions as machines | K1.3 | `function`, parameter, `return`, return vs print | trace a call with an arrow in and out | return vs `pokaz`; parameter and variable share a name | Parsons: function body | `podwoj(n)` |
| **K4.2** | Calling a function from a function | K4.1 | argument vs parameter, nested call | trace the call stack as a stack of sheets | a call "remembers" the last call (R 1.2) | faded | `suma_dwoch`, `wiekszy` |
| **K4.3** | Text tools | K4.2, K1.4 | `import`, `repeat`, `+` for text | predict results of tool calls | `"3" + "4"` | faded | `gwiazdki(n)`, `krzyk(s)` |
| **K4.4** | Mini project: riddle bot | K4.1-4.3, K3.4 | none new | read-first: study 20 lines, then modify | | Use-Modify-Create | modify then extend |
| **K5.1** (S3) | Lists | K3.1 | list, index from 0, `length` | trace index and value | index starts at 0 | Parsons | `najwieksza(lista)` |
| **K5.2** | Numbers with a fraction | K1.5 | `f64`, the dot, `.0`, `toFixed` | predict; note the decimal **dot** vs Polish comma | `7 / 2` vs `7.0 / 2.0` | faded | average of two numbers (`as` only here and only as a tool) |
| **K5.3** | Project: a shop till | all | | Use-Modify-Create | | | extend a given program |

Out of the child course for now (rationale: formal-operational load, R 3.2): `Result`/generics, `switch` on tags, structs, classes, maps, laws. If children finish, they continue in the adult course from A4/A5 (**guess**).

Count of lessons: 24 (guess: 12-15 hours of work at 30-40 minutes per lesson, not measured).

## 11. The adult course: sequence

Survey routes (section 3) land on A0, A1.1, or A4. Strictness in brackets. Pace is faster: a lesson is one page with 5-6 steps.

| Id | Lesson (goal) | Requires | New (max 4) | Trace and predict | Misconception targeted | Parsons / faded | Make and checks |
|---|---|---|---|---|---|---|---|
| **A0.1** (S0) | The computer follows lines; the variable table | none | instruction order, `let`, variable table | predict 3 programs; fill the table | all lines at once; superbug (R 1.2) | Parsons: order 5 lines | 2 lines of own output |
| **A0.2** | `=` stores; old value is gone | A0.1 | assignment, copy (`b = a`), update | trace `a = 5` after `b = a`; table | assignment as equation (R 1.2) | faded | counter task |
| **A0.3** | Yes or no: `true`/`false`, `<` `>` `===` | A0.2 | `bool`, comparison; 3 symbols | read-aloud; predict | `=` vs `===` (R 1.2, 4.2) | Parsons | compare two inputs; **output check** |
| **A0.4** | More comparisons: `<=` `>=` `!==` | A0.3 | boundary; 3 symbols | number-line predict | `<` vs `<=` boundary | faded | price band; **output check** |
| **A0.5** | And, or, not: `&&` `\|\|` `!` | A0.4 | combining conditions; 3 symbols | truth table from real facts | everyday "or"; Boolean operators (R 1.2) | Parsons: discount rule | discount rule on input lines; **output check** shows which combination failed |

(Survey S2: a symbol already ticked gets a recap box instead of a full lesson, so A0.3-A0.5 can shrink to one page for experienced readers.)
| **A1.1** (S1) | Decisions: `if`/`else`/`else if` | A0.3 | `if`, `else if`, block, `;` typed by learner | trace which branch | re-checked condition; all branches run | faded | print the sign of `let liczba = -5; // wejscie` (negatives are known to adults); **output check** |
| **A1.2** | Repeat: `for` and `range` | A1.1 | `for`, `range`, half-open | trace loop table | off-by-one; loop variable | Parsons: countdown | print table |
| **A1.3** | Plans: accumulator, counter, filter | A1.2 | plan names | trace; subgoals | forgetting initial value; Rainfall composition (R 2.7) | faded x2 | sum and divisible-count programs on an input line; **output check**, wrong-plan fixtures |
| **A2.1** (S2) | Functions: parameters and `return`; the scaffold explained | A1.3 | `function`, parameter, return, `import`/`main` explained | trace a call | return vs print | Parsons | small functions |
| **A2.2** | Text and the standard library | A2.1 | `import`, `repeat`, `toUpperAscii`, `+` | predict | text vs number | faded | `krzyk`, `gwiazdki` |
| **A2.3** | Code points (optional) | A2.2 | `chars()`, codes | | letter is not a number | | `ile_samoglosek` (optional) |
| **A3.1** | Lists and indexing | A1.2 | list, `[]`, index from 0, `length`, `push` | trace | off-by-one; list changed by `push` | Parsons | sum and maximum of a list |
| **A3.2** | `map` and `filter` | A3.1, A2.1 | arrow function | predict results | `map` changes the original (R 1.2 guess) | faded | `tylko_parzyste` |
| **A3.3** | Text as data: `split`, `trim`, `join` | A3.1, A2.2 | 4 library functions | predict, empty pieces | | faded | `ile_slow` |
| **A4.1** (S3) | Numbers and types: `i32` vs `f64`, the dot, `as` | A2.1 | `f64`, `.0`, `as`, `toFixed` | predict `7 / 2` | `7 / 2` is 3.5; `as` binds loosely (Audit 0.2) | faded | `srednia(a, b)`; checks show `f64` values via checkkit |
| **A4.2** | `T \| null`: a value that may be missing | A3.1 | `\| null`, `first`, checking null | trace | null as zero | faded | `najmniejszy` |
| **A4.3** | When something can go wrong: `Result` | A4.2 | `Result<T, E>`, `Ok`, `Err`, `switch` on `kind` | trace both branches | Result as the number | Parsons: switch | `dziel`, `opisz` |
| **A5.1** | Own data: `struct`, methods, `mutating` | A2.1 | `struct`, field, method, copy semantics | trace: copy then change | value vs reference (R 1.2) | Parsons | `Prostokat` |
| **A5.2** | One of several shapes: `type` and `switch` | A5.1, A4.3 | union, `kind`, exhaustiveness | predict the compiler's complaint | | faded | shapes with `true`/`false` |
| **A5.3** | `class`: shared things | A5.1 | `class`, `new`, aliasing | two-names diagram | alias vs copy | | wallet |
| **A5.4** | `Map` and `Set` | A3.1, A5.3 | generics `Map<K, V>`, counting idiom | trace | | faded | word counts |
| **A6.1** | Errors that travel: `?` | A4.3 | `?`, same-error rule | trace the early exit | `?` ignores the error | faded | `wiek` parsing |
| **A6.2** | Tests and laws (optional) | A6.1 | `law`, `when` | read aloud a law | tests prove correctness | | write a law (ungraded; flagged as self-check) |
| **A6.3** | Project: calculator | A6.1 | none new | Use-Modify-Create | | | the existing calculator, rewritten with the new template |

**A-fast route** (programmers): page "OxiScript in 10 minutes" from `docs/oxiscript/differences-from-ts.md`, then A4.1.

Count: 5 + 3 + 3 + 3 + 3 + 4 + 3 = about 24 lessons in the main route (guess: 10-14 hours, not measured).

## 12. Reuse of the existing 14 lessons

| Existing | Becomes | Note |
|---|---|---|
| 0.1 values | K1.2-K1.4 and A0.1-A0.2 | split; scaffold hidden; remove the claim of a fix button until it exists |
| 0.2 numbers | K1.5, K5.2 / A4.1 | `f64` deferred; Celsius and Fahrenheit replaced by Polish context (shop prices in zloty) |
| 0.3 decisions and loops | K2.x, K3.x / A0.3, A1.x | split in 4-5 lessons |
| 0.4 functions and text | K4.x / A2.x | codes optional |
| 0.5 result | A4.3 (not in child course) | moved |
| apprentice 1-4 | A5.1, A5.2, A3.x | arrays split |
| craftsman 1-5 | A5.3, A5.4, A6.x | calculator kept as project |

The calculator project and the per-failure-kind checks of craftsman/05 and 03 are kept as models (Audit D6).

## 13. Implementation order in slices (rough sizes are guesses)

Sizes: S = under 1 day, M = 2-4 days, L = 1-2 weeks, in lead-plus-agents effort; not measured.

| Slice | Content | Size | Gate |
|---|---|---|---|
| **0** | Spikes: (a) column-preserving S0 wrapper and `pokaz` rewrite, (b) same-line import hoist, with `oxi check` evidence, (c) in-browser fix JSON exposed to `lesson.js`, (d) decide D1 vs KV for counters | S-M | the lead reads the spike notes |
| **1** | Shared infra: file layout, glossary and its CI, front-matter validation (concept cap, symbols, ASCII), grader G1-G4, G10, G13 | M-L | existing 14 lessons still pass grader; CI green |
| **2** | Step engine and hint ladder (G5, G6, G8) with one demo lesson in each course | L | owner plays the demo lesson |
| **3** | Telemetry module, notice, opt-out, endpoint and storage, stats script (G12, section 7). Cloudflare log check is a task here, **not a blocker** (decided 2026-12-01). | M | no-network-before-notice test; log check done |
| **4** | Child K1 (5 lessons) | L | owner + 2 children, think-aloud |
| **5** | Adult survey and A0 (3 lessons) | M-L | owner + 3 adult novices |
| **6** | Child K2-K3 (9 lessons) | L | counters + sessions |
| **7** | Adult A1-A3 | L | counters + sessions |
| **8** | Child K4-K5, adult A4-A6, P2 stretch | L each | |
| **9** | Revision loop (section 7.5) starts after about 30 opens per lesson; legacy course redirected | ongoing | |

Why this order: infrastructure before content (the audit shows the missing mechanisms, not the wording, are the biggest problems, Audit ranking 1-2); the first lessons are the ones that decide dropout (R 4.3: syntax errors dominate novice failures); telemetry before writing most lessons so the first learners already produce data, but only after the privacy check.

## 14. Risks and unknowns

* **Largest unknown:** none of the proposed lesson sequences has been tested on a real novice; every lesson count and unlock threshold is a guess.
* The S0 wrapper (hiding `main`) may introduce confusing line numbers or hide things that must later be unlearned (a guess at risk: a learner who never saw `main` finds the first real program confusing; mitigated by the one-time scaffold lesson A2.1/K4.1).
* Polish ASCII output looks poor and may reduce the readability for children; acceptable per decision, but worth asking children (**guess**).
* Telemetry legal position, especially children: not examined; the owner takes responsibility (decided 2026-12-01).
* Evidence that predict/trace/Parsons/subgoals work comes from CS1 and school studies in other languages; none was run on OxiScript or on a gradual strictness model of this kind, and some of the sources were read only as abstracts (R section 0).
* The cost of two courses (decision 1) is accepted but should be re-examined after slice 5 (does the child course really need different tasks?).

## 15. Questions: answered and still open

**Answered 2026-12-01:** (1) age band 11-14, argued against the curriculum in 2.1; 9-10 not targeted; (2) child sessions with parental consent, no recordings, notes only; (3) counters enabled on the owner's responsibility, log check kept as a task; (4) no Polish readings of keywords, only explanations for reading symbols; (5) Polish ASCII identifiers in the adult PL course too, English identifiers in the English course, English allowed on the programmers' page; (6) the learner types `;` from lesson one.

**Still open (small):**
1. Which grade does each kids level really match? Needs one Polish informatics teacher to confirm the guesses in 2.1.
2. The new 2026 curriculum text (Dz.U. 2026 poz. 378) and the klasy I-III wording were not read by me; one person should read them before we claim "bridge from Scratch" in public text.
3. Are the symbol-reading explanations (`===` "jest równe") wanted on every lesson by default or in an expandable panel? (Default proposed: expandable; the adult survey item S12 sets it.)
