# Audit of the OxiScript course (8.W2) against the teaching literature

Status: research note, 2026-11-30, based on `main` at c9eea70. Literature and evidence tags (E1-E4, FT/AB/MEM) are defined in `docs/research/teaching-programming.md`; section numbers like "R 2.3" point into that file.

## A. Method and scope

* Read all 14 lessons: `sites/course/<level>/<nn>-<slug>/{en.md, pl.md (sampled and measured), starter.oxs, solution.oxs, checks.oxs}`, the grader (`grader.mjs`), the lesson page (`lesson.js`, `pages.mjs`) and `AGENTS.md`.
* **Concept inventory** by script (`/vectorlegis_ssd_pool/oxiterm/scratch/pedagogy/inv.py`, crude regexes): for ~45 constructs, the first lesson where each appears in code (starter or a code fence of the lesson) versus the first lesson whose prose mentions it in backticks. The numbers below ("new constructs") are lower bounds because the regexes see only syntax, not concepts like "accumulator" or "early return".
* Greps over all lessons and `pages.mjs` were run before writing that anything is "never" taught: `true`/`false` in level zero, `!`, "predict/trace", fix button.
* Not done: the learner-facing text was not user-tested; no child or adult has used these lessons in this study. The verdicts are expert judgement against the literature, not measurements. Floating-point equality in checks was reasoned about (Python double arithmetic), not run through `oxi`.

### Course-wide facts established by grep/reading

1. **Zero of 14 lessons ask the learner to predict or trace anything.** The only match for predict/trace/guess is a "guessing" in apprentice/04. Examples state their results ("`demo()` gives 5", "gives 13 + 2 + 1 = 16").
2. **Every lesson ends with 3-6 write-from-scratch (or fill-the-body) tasks.** No Parsons task, no "find the bug", no "what does this print".
3. **The hint is the solution.** Each hint `:::details` block gives the code; additionally a "Show a solution" panel shows the complete solution (`pages.mjs`: "Try first. Looking is allowed, ..."). There is no graduated hint ladder.
4. **The lesson editor is a plain `<textarea>`** with a diagnostics list underneath (code, title, message, line:col). **Lesson 0.1 says "the editor will show an error with a button that adds [the semicolon] for you"; no such button exists on the course page** (the buttons are Check, Run, Stop, Reset). This is a false statement in the very first lesson.
5. **Constructs used before they are explained** (script + manual check): `import`, `export`, `main`, `log.write(2, ...)`, `void`, `//` comments in lesson 0.1's starter; `else` and `||` before lesson 0.3/0.4 text covers them in code; `true`/`false` literals (first used in apprentice/03 `isRound`, never introduced; level zero never shows a `true` or `false` literal although it explains `bool`); `<T>` in `Result<i32, string>` (0.5) with no explanation of what the angle brackets mean; `a[i]` indexing in the calculator starter.
6. **`!` (not) is never taught.** `&&` and `||` are introduced in one sentence of prose in 0.3 with no code example; `&&` first appears in code in craftsman/04. `||` first appears in code in a *solution* (0.4 `countVowels`).
7. **Comparison operators** `< > <= >= === !==` are introduced in one sentence in 0.3 with six symbols and no worked demonstration; `<` first appears in code in a solution.
8. **`=` versus `===`** is addressed by one sentence in 0.3 ("one `=` stores a value, `===` asks a question"), but `lives = lives - 1` is shown in 0.1 with no comment on how it differs from a maths equation.
9. **Failing-check feedback**: for `i32` and `string` results the message shows the learner's actual value; for `f64` results (`check_average`, `check_fahrenheit`, apprentice/03 `check_area`) it does not, because an `f64` cannot yet go into a template (the lesson itself says so: "Putting an `f64` straight into backticks does not work yet"). For arrays (`check_even`, `check_doubled`) only the length is shown. If the learner renames a function the message is a single generic sentence, `needsFn`: "The checks could not find what they need in your code ... Compare it with the starter code."
10. **Compiler diagnostics are shown raw** (`OXS-E0xxx` + title + message). Traps get a translated sentence plus a code, which is good (`trap_out_of_fuel` -> "instruction limit reached (infinite loop?)", `trap_bounds` -> "index outside array or string").
11. **Polish learners**: PL text is 10-20% shorter and has shorter sentences than EN (script: ~4.7-8.9 words per sentence in PL vs 5.7-10.4 in EN after removing code), which is good. But all identifiers, keywords and output strings in code stay English (`Lives left: `, `"negative"`). Polish uses a decimal comma: `2.5` and `100.0` are foreign. Hint for the backtick key says "the key left of 1": true on a US/Polish-programmer layout, **not** on every phone keyboard, and the `|`, `&` and backtick are slow to find on a phone.

### Readability and density (script output)

| Lesson | EN words (prose, code removed) | EN avg words/sentence | PL words | bold new terms | New constructs in code (lower bound) |
|---|---|---|---|---|---|
| 0.1 values | 343 | 9.8 | 292 | 6 | 12 |
| 0.2 numbers | 287 | 6.1 | 252 | 2 | 3 (+ int/float split, `/` semantics, `%` mentioned) |
| 0.3 decisions | 229 | 6.7 | 212 | 2 | 5 (+ 6 comparison ops, `&&`, `||`, `%`, bool) |
| 0.4 functions | 222 | 5.7 | 191 | 5 | 0 by syntax, but ~8 concepts (see table) |
| 0.5 result | 209 | 8.4 | 186 | 0 | 4 (+ generics, `kind`, `.value`, `.error`) |
| 1.1 structs | 228 | 6.0 | 188 | 7 | 4 |
| 1.2 arrays | 265 | 8.3 | 223 | 3 | 3 (+ index, push, map/filter, null, import x2) |
| 1.3 unions | 239 | 8.0 | 193 | 2 | 1 (+ type alias, `|`, literal types, narrowing) |
| 1.4 text | 225 | 6.8 | 195 | 0 | 0 (nine library functions) |
| 2.1 classes | 244 | 6.8 | 206 | 4 | 2 |
| 2.2 collections | 256 | 8.5 | 216 | 7 | 0 (generics, ten methods) |
| 2.3 errors | 249 | 8.6 | 217 | 3 | 1 |
| 2.4 tests/laws | 363 | 10.4 | 310 | 5 | 5 |
| 2.5 calculator | 339 | 7.9 | 289 | 1 | 1 |

The prose is short and sentence length is fine. The problem is not reading difficulty; it is **concepts per lesson and unstated prerequisites**.

## B. Lesson-by-lesson audit

Legend for verdicts: **OK** / **Hard** (works with help) / **No** (do not give to this audience as written). Child = about 10-12 years. Adult = never programmed.

### Lesson 0.1 Values and variables

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | Quotes (`"`) as text delimiters; the word "string"; keyboard: backtick (Polish: "odwrotny apostrof"; "key left of 1" is layout dependent), `$`, `{}`; reading English code words (`const`, `let`, `function`, `return`, `import`, `export`, `void`, `main`); what a "type" is (`i32`, `string`) and "32-bit"; what `log.write(2, ...)` means (level 2? the number is never explained); what `import { Log } from "host:log"` is. The starter's `main` is a ready-made 5-line block whose every word is new. |
| (2) Concepts at once | program, value, string, integer + `i32`, variable, `const`, `let`, assignment (`lives = lives - 1`), `;`, template literal `${}`, function (shown, deferred), parameter, return, type annotation, `//` comments, `import`, `export`, `main`, `log.write`. **About 12-18 concepts.** Overload. |
| (3) Misconceptions triggered | Assignment as an equation (`lives = lives - 1` is false in maths; Swidan et al. R 1.2; Pea). Box metaphor hides overwrite (R 1.4); `const` "box that never changes" invites asking "so why is it a variable". `report(lives)`: the parameter is named like the local in `livesLeft()`; a novice may think they are the same box. Superbug: `"Lives left: "` is typed output, the learner may believe the computer "knows" what they mean. Not addressed anywhere. |
| (4) Read/predict/trace first? | Partly: the first instruction is "Press Run" and a program already prints `Hello, Oxi!`. No prediction, no trace; the example `lives = lives - 1` is a statement, not a traced state change. |
| (5) Task and checks | Task: edit one line; the hint literally gives the line. Good size. `check_report` shows the actual value on failure (`report(2) should give "Lives left: 2", but gave ""`): good. The sentence "the editor will show an error with a button that adds it" is **false** (no such button on the course page). |
| (6) Child verdict | **Hard.** A confident 11-12-year-old can do the edit; the surrounding unexplained scaffolding (`import`, `main`, `log.write(2`) is noise and the typing load is high. |
| (6) Adult verdict | **OK with gaps.** The adult will accept the scaffold on faith but is left with "what is that `2`". Better than lesson 0.3 onwards. |

### Lesson 0.2 Numbers

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | Decimal fractions (klasa IV-V, R 3.3) and the **dot** as decimal separator (Polish uses a comma); remainder (klasa IV); the idea that a computer stores things "differently", "floating point", "32/64 bit"; operator precedence ("`as` binds more loosely than `+`"); the Celsius-to-Fahrenheit formula (Polish learners use Celsius and have never needed Fahrenheit: the context is foreign). |
| (2) Concepts at once | integer vs float types (`i32`, `f64`, mention of `i64`, `u8`), literal `.0` rule, `+ - * /`, integer division truncation, `%`, the refusal to mix types, `as`, precedence of `as`, `import { toFixed } from "std/string"`, standard library, `toFixed(n, digits)`, why `f64` cannot go in a template. **About 10.** And all of it is about the *type system*, not about problem-solving. |
| (3) Misconceptions triggered | `7 / 2` is 3.5 (addressed in prose, a good moment); `2.0` vs `2` are "the same" (addressed); precedence of `as` (stated, not exposed); "`3 + 0.5` is refused with a typed variable on each side" is hard to parse and is not true of all literals. The superbug: "why won't it just add them" is exactly the question left unanswered. |
| (4) Predict first? | No. The surprising results (`7 / 2` is `3`) are stated, not predicted. |
| (5) Task and checks | `average`: needs casting + precedence + float literal in one expression; `minutes`: needs choosing between the two divisions; `toFahrenheit`: formula given. Checks use exact `!==` on floats with inputs 100.0 and 0.0; common variants (`c * 1.8 + 32.0`, `(c / 5.0) * 9.0 + 32.0`) give exact results for those inputs in IEEE doubles (checked in Python), so the risk is low but invisible. **The failure message never shows the learner's value** (`average(1, 2) should be 1.5`), so a learner whose program returns 1.0 or 0.0 cannot see the difference; the same for Fahrenheit. This is the single most harmful feedback gap in level zero because the lesson is already the first with surprises. |
| (6) Child verdict | **No.** Needs decimals with a point, remainders and a type-system digression; the formula is foreign. |
| (6) Adult verdict | **Hard.** The `as` precedence rule at lesson two is a rule about the *tool*, not about the problem. An adult will push through but with the impression that the language is picky. |

### Lesson 0.3 Decisions and loops

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | The signs `< > <= >=` (`<`/`>` are taught early in primary school; `<=`/`>=`: the symbol `≤` appears as notation already in klasy IV-VI (e.g. `0 ≤ r < b` in the remainder requirement), but inequalities as a topic come only in klasy VII-VIII, so a 10-12-year-old may recognise the sign without having used it actively; see R 3.3 and the unverified klasy I-III note); the **spoken forms** of `===`, `!==`, `&&`, `||`; logical "and"/"or" as an exact (inclusive) operation versus everyday speech ("tea or coffee"); the `...` notation for "1 + 2 + ... + n"; negative numbers (klasa VI) in `sign(-5)`; "divides exactly by 3" as `n % 3 === 0` (remainder 0 = divisible); a **bool** as a "value" (George Boole is not what the learner needs); what the **braces** `{ }` and **parentheses** around conditions delimit; early `return` inside an `if` ends the function (never explained), `else if` chains. Keyboard: `||`, `&&`, `%`, `{`, `}`. |
| (2) Concepts at once | `if`, `else if`, `else`, `bool`, six comparison operators, two logical operators, `for ... of range(a, b)`, half-open `range`, loop variable per round, `const` in a loop, `%`, accumulator (`total = total + i`), counter, early return, three tasks each needing a *different plan*. **About 16-20.** Highest overload in level zero. This is two lessons (decisions; loops) plus a third (patterns). |
| (3) Misconceptions triggered | `=` vs `===` (one sentence); loop-variable keeps its value / is "the same box" (`const i` explained); `range` end-exclusive off-by-one (addressed in prose twice; good); `if` as guard re-checked (not addressed); `and`/`or` inclusive/exclusive and *both operands needed* (Grover and Basu, R 1.2; unaddressed); chained `else if` meaning "only if the previous ones failed" (unaddressed); `sign(0)`: learners often write `n > 0` / `n < 0` only and miss the third branch (the checks catch it). Accumulator initialisation, and `countThrees` mixing a filter, a counter and a loop: the Rainfall-style plan composition (R 2.7) with no plan names. |
| (4) Predict first? | No. A `describe(n)` example and a `countDown()` example are shown with no "what does `describe(50)` return?" and no trace of `total` over the iterations. |
| (5) Task and checks | Three tasks escalate sharply: `sign` (decision), `sumTo` (loop+accumulator), `countThrees` (loop+if+counter+%). The check messages show the learner's value for ints and strings, include edge cases (`sumTo(0)`, `sumTo(100)`: defeats hard-coding), and the infinite loop is caught with a translated trap. Good. Missing: no hint ladder; `sumTo` needs `range(1, n + 1)` which the hint gives. |
| (6) Child verdict | **No.** Too many unexplained symbols; the child will copy the hint without a model. |
| (6) Adult verdict | **Hard to overloaded.** Adults with school maths cope with `<`, `>` but are surprised by `===`, `&&`, `||`; the lesson tells them in one sentence. Expect a high dropout here. |

### Lesson 0.4 Functions and text

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | That `a` is **97** (ASCII/Unicode code points), and "the code of the character" as a concept; `&&`-less `||` of five equality tests; `repeat`, `toUpperAscii` ("Ascii"?); what a module/`import` is; "capital letters". |
| (2) Concepts at once | function definition formalised (parameters, result, call, `void`), return type annotation, `import { a, b } from "std/string"`, standard library, string `+` (and its limits with numbers), `s.chars()` loop, code points, comparing a char to a number, `||` chain, counting pattern, four tasks. **About 9-10.** Note the *inversion*: functions were used from lesson 1 and are formalised only now (that inversion is acceptable under "use, then name"). |
| (3) Misconceptions triggered | "A letter is not a number": `c === 97` is a magic-number puzzle; the learner has no way to check that 97 is `a` (no spelling `"a"` for a code). Parameter vs argument vocabulary. Superbug: `shout("hi")` "just works" because `toUpperAscii` exists; *where the helper comes from* is the real question. |
| (4) Predict first? | No. `repeat("ab", 3) + toUpperAscii("hey")` is an obvious prediction exercise and is not used. |
| (5) Task and checks | `biggest` / `stars` / `shout` are 1-3 line tasks, then `countVowels` is a jump (loop + codes + five-way `||`). Hints give the structure. Check messages show actual values. |
| (6) Child verdict | **Hard.** Parts 1-3 are fine for a child; part 4 is a code-table puzzle. |
| (6) Adult verdict | **OK.** The best-paced lesson of level zero if `countVowels` is made optional. |

### Lesson 0.5 When something can go wrong

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | "exception" (the lesson contrasts with a concept the learner does not have, so the contrast is meaningless for a true beginner); **type parameters** `Result<i32, string>` (angle brackets); what a "tag"/`kind` field is; the word "exhaustive"; reading `r.value` / `r.error` as "the field exists only in this case". |
| (2) Concepts at once | failure as a value, `Result<T, E>` (generic with two parameters), `Ok`, `Err`, `switch`, `.kind`, string-literal cases, `r.value`, `r.error`, exhaustiveness, no fall-through, two functions calling each other (`describe` -> `divide`), error text. **About 10-12**, of which generics and tagged unions are formal-operational topics at *level zero*. |
| (3) Misconceptions triggered | `Result` seen as a number (`divide(10, 2) === 5`); `r.value` accessible without the check; "no fall-through" vs `break` assumed from other languages (irrelevant for true beginners). The checks for `divide(1, 0)` assume integer division by zero is the only error source: a learner may wonder why not return 0. |
| (4) Predict first? | No. |
| (5) Task and checks | `divide` is 4 lines; `describe` copies the `show` example from the lesson text (good: Use-Modify-Create works here). Check messages show the learner's value or the unexpected `Ok` value. Fine. |
| (6) Child verdict | **No.** Generics and tagged unions. |
| (6) Adult verdict | **Hard.** A very steep step after 0.4; recommend moving it to level 1 and teaching `bool` / `T | null` first. |

### Lesson 1.1 Your own data type (structs)

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | "structure", "field", "method" vocabulary; rectangles (area = w*h, fine); dot notation as "belongs to"; `this`; the idea of a *copy* ("an independent copy"). |
| (2) Concepts at once | struct declaration, fields, object literal and the *rule that it needs a type from context*, field access, method, `this`, `mutating`, value semantics (copy on assign), `const` vs `let` interplay with `mutating`, `bool` return. **About 9.** |
| (3) Misconceptions triggered | value vs reference ("changing one does not change the other" stated, never demonstrated: Qian and Lehman R 1.2 list this); `this` as a keyword vs a name; `mutating` as noise; the learner's confusion between a *type* (struct) and a *value*. |
| (4) Predict first? | No: copy semantics is asserted, not exposed with a two-variable trace (`const a = ...; let b = a; b.x = ...; a.x ?`). |
| (5) Task and checks | Four tasks, three of which are 1-line; `grow` requires a `mutating` method (the check calls it correctly). Good topic; the checks show names and sizes, not the learner's actual rectangle on failure for `grow`. |
| (6) Child verdict | **Hard.** A child can model a rectangle; `mutating` and value semantics are beyond a first pass. |
| (6) Adult verdict | **OK.** |

### Lesson 1.2 Lists of values (arrays)

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | Zero-based indexing ("counting starts at 0"); array type syntax `i32[]`; **arrow functions** `(x: i32): bool => x > 10` (a function as a value: a formal-operational idea); "predicate"; "sorted"; `null` as absence. |
| (2) Concepts at once | array, type `i32[]`, `length`, indexing, out-of-bounds stop, `push`, `for ... of`, `filter`, `map`, arrow function with typed parameters and return type, `T | null`, null-handling, `first`, `sortI32`, two imports, immutability of `map`/`filter`. **About 12-14.** Second most overloaded lesson. |
| (3) Misconceptions triggered | off-by-one with `xs[xs.length - 1]` (stated); `map` mutating the original (denied in prose); arrow function body as expression vs block; `null` as zero. None exposed by an item. |
| (4) Predict first? | No. `demo([5, 12, 20])` is a perfect example that is never asked. |
| (5) Task and checks | Four tasks. `smallest` through `sortI32` dodges the "find the minimum" plan, which hides the key skill (accumulate a minimum). `check_even` and `check_doubled` show only the *length* of the learner's array, not its contents. |
| (6) Child verdict | **No** (arrow functions, null). |
| (6) Adult verdict | **Hard.** Split into arrays/loops and higher-order functions. |

### Lesson 1.3 One thing, several shapes (unions)

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | Circle/rectangle/square area; the word "union" (maths: set union); "discriminant"; `type` alias; type narrowing by `switch` (the lesson says "inside a case you can use the fields that kind has"); `true`/`false` literals (**first appear in the starter of `isRound` (`return false;`) and the solution, never introduced**). |
| (2) Concepts at once | `type` alias, `|` of object shapes, string-literal `kind`, `switch` over `kind`, narrowing, exhaustiveness, adding a variant forces updates, making a value with a declared type, float literals. **About 9.** |
| (3) Misconceptions triggered | "square is a rectangle" (OOP instincts: the lesson makes `square` its own kind, which is the right move but unexplained); `switch` in other languages falls through. |
| (4) Predict first? | No. |
| (5) Task and checks | `area` is mostly given (use-modify); `name(s)` writes a whole `switch`; `isRound` needs `true` and `false` (first use in the whole course). `check_area` compares floats exactly and does not show the learner's number. |
| (6) Child verdict | **No** as written. |
| (6) Adult verdict | **OK.** A good lesson once the earlier ones are lighter. |

### Lesson 1.4 Working with text

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | "separator"; "empty piece" (two separators in a row); UTF-8 bytes vs letters (`ł`); `unwrapOr` as a generic combinator; remembering `Result` from lesson 0.5. |
| (2) Concepts at once | `split`, `trim`, `parseInt32`, `join`, `unwrapOr`, `byteLength`, empty string check, composition `unwrapOr(parseInt32(trim(s)), 0)`, three imports from three modules, UTF-8 note. **About 9 API items.** A catalogue lesson. |
| (3) Misconceptions triggered | Nested call evaluation order (inside-out) is never traced; "`.length` doesn't exist to stop you guessing" invites the opposite of the intended effect. |
| (4) Predict first? | No. `split("a,b", ",")` is shown with its result; asking for the result of `split(" a  b ", " ")` would expose the empty-piece rule. |
| (5) Task and checks | `wordCount` (split + skip empties + count) and `totalScore` (split + map + sum with a fallback) are real plan-composition tasks (R 2.7); no plan names or subgoals are given and the hint is code. `check_words` etc. show the learner's value. |
| (6) Child verdict | **Hard** for the first two tasks, **No** for the last two. |
| (6) Adult verdict | **OK.** Useful and motivating (real text processing); needs subgoal labels. |

### Lesson 2.1 Classes

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | Identity, aliasing ("two names for one thing"), "reference"; `new`; "constructor-less" field initialiser; `+=`. |
| (2) Concepts at once | class vs struct, reference semantics, `new`, field defaults, aliasing `const b = a`, methods without `mutating`, `const` on the name vs the object, `+=` family, when to choose which. **About 9.** |
| (3) Misconceptions triggered | Aliasing and reference vs value (a famously persistent misconception, Qian and Lehman R 1.2); `const` means "immutable object". Addressed in prose, never exposed by a question. |
| (4) Predict first? | The `demo()` example is the best prediction candidate in the course ("gives 5") and it states the answer. |
| (5) Task and checks | `Wallet` tasks are small and meaningful; `check_shared` tests the idea (aliasing). Good. |
| (6) Child verdict | **No.** |
| (6) Adult verdict | **OK** with a diagram of two names pointing at one wallet. |

### Lesson 2.2 Maps and sets

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | Generic type syntax `Map<string, i32>`; "key"/"value"; "set" (maths); inconsistent API (`size()` is a method, array `length` a property). |
| (2) Concepts at once | Map, Set, generics, `new Map<K, V>()`, `set`, `getOr`, `has`, `remove`, `size()`, `keys()`, `values()`, `add`, the counting idiom. **About 12.** |
| (3) Misconceptions triggered | "set" order; `getOr` vs `get`; the counting idiom `counts.set(word, counts.getOr(word, 0) + 1)` (explained inside-out: good). |
| (4) Predict first? | States the answer ("13 + 2 + 1 = 16"). |
| (5) Task and checks | Good tasks; `hasDuplicates` builds on `uniqueCount`. |
| (6) Child verdict | **No.** |
| (6) Adult verdict | **OK.** |

### Lesson 2.3 Errors that travel

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | "Three nested switches would bury the point" presupposes the learner has written nested switches; knowledge of the ternary "choice you know from other languages" (**the learner does not know other languages**); the same-`E`-type rule. |
| (2) Concepts at once | `?` operator, early exit, error-type equality, spacing rule `f()?` vs `c ? a : b`, `Result` chaining, handling at the edge, three tasks. **About 6.** Fine. |
| (3) Misconceptions triggered | `?` as "ignore the error" (denied in prose: "yet nothing is ignored"); ternary confusion (mentions a thing the learner may not have). |
| (4) Predict first? | No: a trace of `sumAges(" 1 ", "x")` would be the lesson. |
| (5) Task and checks | Five checks that map to failure kinds (good "misconception detector" style). |
| (6) Child verdict | **No.** |
| (6) Adult verdict | **OK.** |

### Lesson 2.4 Tests and laws

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | "property" / "for all"; implication ("when ... then"); that the last line of a law has no semicolon (a break of the mandatory-`;` rule the learner has been told is universal); mathematical reading of `clampTo` and `median3`. |
| (2) Concepts at once | unit tests (as the grader), laws, `when`, "may only call plain functions", "nothing runs laws yet" (honest note), `<=`, `>=`, `&&`, clamp, median, adding a law of your own. **About 9**, longest lesson (363 words EN). |
| (3) Misconceptions triggered | Test = proof; "if my function passes the checks it is correct" (the lesson says tests cover only chosen inputs: good). |
| (4) Predict first? | No. Reading two laws aloud is the closest to reading-first in the course, but it asks for no answer. |
| (5) Task and checks | **The third task (write your own law) is not graded** and the lesson says laws do not run. A learner cannot tell whether their law is right. `median3` is a case-analysis puzzle (six orders) with only a hint. |
| (6) Child verdict | **No.** |
| (6) Adult verdict | **Hard** (abstract; reward is invisible). Reposition as an optional enrichment. |

### Lesson 2.5 A small project, a calculator

| Item | Finding |
|---|---|
| (1) Hidden prerequisites | Everything from 0.5, 1.4, 2.3; indexing `parts[0]`; the idea of parsing text. |
| (2) Concepts at once | Integration lesson: four functions, a given `calculate`, three tasks. Few *new* concepts (indexing). |
| (3) Misconceptions triggered | "7 / 2 is 3" noted; whitespace in input. |
| (4) Predict first? | Partly: "read how the pieces fit" in `calculate`. This is the best Use-Modify-Create step in the course. |
| (5) Task and checks | Six checks mapping to error kinds, well designed. Hint reveals structure. |
| (6) Child verdict | **No** (depends on all earlier lessons). |
| (6) Adult verdict | **OK**, and the best motivational payoff ("you wrote a small interpreter"). |

## C. Ranked list of the worst problems

Ranking is by (expected harm to the learner) x (how many learners it hits). Evidence for each is in the audit above and in the review.

1. **No predict/trace step anywhere (0 of 14).** The literature (R 2.3, 2.4, 1.1) says reading and tracing precede writing; the course asks learners to write from the first minute and states the surprising results instead of letting the learner guess them.
2. **No notional machine.** There is no model of "what the computer does with the variable box on each line". `lives = lives - 1` is the learner's first line and is not traced. Misconceptions (assignment as equation, loop variable, aliasing, struct copy) are explained by sentence, never exposed. (R 1.1, 1.2.)
3. **Lesson 0.3 is two or three lessons in one.** About 16-20 concepts: `if`/`else if`, six comparison signs, two logical operators, `range`, accumulator, counter, remainder, early return. The comparison and logic signs (`< > <= >= === !== && ||`) are listed in two sentences with no code, no spoken form and no exercise per sign; `!` is never taught; `true`/`false` are never shown. (R 1.2, 3.3, 4.2.)
4. **`true` and `false` are never introduced in level zero, and `!` never at all.** `bool` is named; the first `true`/`false` appears in apprentice/03 (`return false;` in the starter of `isRound`).
5. **0.5 puts generics and tagged unions in level zero.** `Result<i32, string>` and `switch (r.kind)` are formal-operational concepts; for children it is out of reach, for adults a cliff after 0.4. (R 3.2.)
6. **0.2 is a lesson about the type system, not about numbers.** Integer vs float, `.0`, `as`, `as` precedence and `toFixed` in one lesson, with a Celsius/Fahrenheit task foreign to Polish learners and a decimal point foreign to Polish orthography. Its checks do not show the learner's `f64` result. (R 5.1, 3.3.)
7. **Unexplained scaffolding in the very first lesson.** `import`, `export`, `main`, `log.write(2, ...)`, `void` are used; "the editor will show an error with a button that adds [the semicolon]" is false for the course page. (First impressions; R 4.4, Hedy principle 2.)
8. **Hints are solutions; no graduated help; "Show a solution" one click away.** No faded examples, no subgoal labels, no Parsons tasks. (R 2.1, 2.2, 2.5.)
9. **Feedback gaps.** `f64` and array results hide the learner's value on failure; renaming a function gives one generic sentence (`needsFn`); compiler diagnostics are shown raw with code names. No failing check names the likely misconception. (R 6.1-6.3.)
10. **Plan-composition tasks without plan names.** `countThrees`, `wordCount`, `totalScore`, the calculator are Rainfall-type composition problems (R 2.7) given as plain "write this" tasks with code hints; the hints should name the plan (counter, filter, accumulator, fallback) rather than reveal code.
11. **Language and culture.** English keywords, identifiers and output strings in the PL course; decimal point; Fahrenheit; backtick key location. (R 3.5.)
12. **Level 2 laws lesson ungraded and abstract**; a lesson whose third task has no feedback. And `ternary`, `exception`, "other languages" references assume prior programming knowledge.

## D. Recommendations

Each item carries its supporting sources by section number of `teaching-programming.md` ("R x.y") and an evidence tag.

### D1. Proposed new sequence

A **Level 0 "Reading" (Warm-up, about 4 short lessons, no writing of statements beyond one value)** before today's 0.1. Everything below is opt-out for adults who already know the material, via a small pre-check.

| # | Lesson | What is new | Notes |
|---|---|---|---|
| W1 | **The computer follows lines** | Read a 4-line program; predict its output; Run; compare. A *variable table* (name -> current value) drawn next to the code, one row updated per line. Only `print`-like output and `let`. | Notional machine: R 1.1; PRIMM Predict/Run: R 2.4. Output text in learner's own language. |
| W2 | **A variable remembers; `=` stores** | `let x = 3; x = x + 1;` traced with the table; the old value crossed out; "read `=` as 'becomes' or 'is set to'". Misconception question: "after `let a = 1; let b = a; a = 5;` what is `b`?" | R 1.2, 1.4. No `const` yet (add in W4). |
| W3 | **Yes or no: comparing** | `true`/`false` as the answer to a question about a *relationship*; `<`, `>`, `===`, `!==` each with its spoken form and 3 tiny predict items; `<=`, `>=` as "less than **or equal**" with the number-line picture; `&&` and `||` with a truth table built from *two concrete facts* ("it is raining AND I have an umbrella"), then `!`. | R 1.2 (Grover and Basu), 3.3 (grades), 4.2 (spoken forms). Hedy puts `==` last: R 4.3. |
| W4 | **Text and `const`; the template** | Quotes, template with `${}`, `const` as "this name never changes". | Today's 0.1 content, minus scaffolding. |

Then today's course, reordered and trimmed (a lesson is about 4-6 *new* ideas):

* **0.1** Values and variables (the old 0.1, but starting from W1-W4, and with the scaffold `import/export/main/log.write` hidden or explained as "the stage the program plays on").
* **0.2a** Decisions (`if`/`else`; one comparison at a time; `else if`) with predict/trace.
* **0.2b** Repeating (`for`, `range`, accumulator) with a *trace table* of `total` and `i` per round.
* **0.2c** Patterns: counter and filter (`countThrees`), after 0.2b has been traced.
* **0.3** Functions (formalise) and text (`repeat`, `toUpperAscii`, `+`); make the vowel counter optional; explain code points only if used.
* **0.4** Numbers and types (the old 0.2), after the learner has met `i32` only; Polish context (zloty, minutes, kilometres, Celsius only).
* **1.x** Result moves to level 1 ahead of or together with `T | null`; structs, arrays (split: arrays/loops; map/filter/arrow functions later), unions, text.
* **2.x** unchanged order; laws as optional enrichment with an ungraded-but-self-check flag.

Supporting: R 2.3 (read/trace before write), 2.4 (PRIMM), 4.3 (Hedy one change at a time), 3.2 (age-appropriate abstraction).

### D2. Separate tracks for children and adults?

**Recommendation: one engine and one lesson skeleton, two content "skins", and a gating difference, not two courses.**

| Aspect | Child (10-12) | Adult |
|---|---|---|
| Domain of examples | a game: lives, scores, a robot, a drawing, a story | work and life: money, dates, a shopping list, a spreadsheet-like table |
| Order of ideas | concrete output first; one idea per lesson; Parsons/drag tasks; **fewer symbols** (`<=`/`>=` only after the number-line picture, since children may know `≤` as notation but have not used it; no generics before level 2) | faster pace, more text per page, `Result`/generics earlier |
| Failure-first (R 2.6) | **no**; show a worked example first (primary-school moderator) | short "try it first" investigations are acceptable |
| Language | Polish example identifiers and output texts (R 3.5); optional keyword aliases later | English keywords ok; Polish output texts |
| Prerequisites | do not assume klasa VI-VIII maths; do not rely on `<=`, `>=`, negatives, `%` being active knowledge: introduce each concretely (R 3.3) | assume school maths; explain symbols' spoken forms anyway |
| Evidence | R 2.6, 3.2, 3.3, 3.4 | R 4.1, 4.3 |

Rationale: the *misconception content* and the lesson skeleton are shared; what differs is context, pace and symbol load. Two separate courses doubles the maintenance (this repo already maintains EN + PL).

### D3. The lesson template

For every lesson, in this order (PRIMM plus Parsons plus subgoal labels, R 2.2-2.5):

1. **Why** (one sentence: what this lets you do).
2. **Predict** (2-3 items with a visible answer-reveal; at least one *misconception probe*, e.g. `b` after `a = 5`).
3. **Run** (a button that runs the example; learner compares).
4. **Investigate** (trace table filled in, or "what does this line do?"; one item reads code *aloud*: R 4.2).
5. **Worked example with subgoal labels** (2-4 labelled steps; R 2.2).
6. **Faded example** (one step missing, then two).
7. **Arrange** (Parsons: reorder lines with 1 distractor; R 2.5).
8. **Modify** (change a working program to do something visible).
9. **Make** (write one function from a short spec; hints as a ladder: nudge, plan name, almost-code, full solution gated by a delay or after 2 attempts).
10. **Recap and pitfalls** (the likely misconception, and the spoken form of every new symbol).

### D4. How the auto-grader should talk to a beginner

Based on R 6.1-6.3 (evidence mixed, so measure; see D7).

* Always show **what was called, with which arguments, what the learner's function returned, and what was expected**, for every type. For `f64` show the number via `toFixed(x, 3)`. Caveat: `compose()` appends the checks after the learner's code, so an import inside the checks file would land mid-module and, in 0.2, duplicate the starter's own `import { toFixed }`; the grader must inject or dedupe the import, as it already does for `Log` (untested with `oxi check`). For arrays show the list as text.
* Name the difference in plain words ("one too many", "the sign is reversed", "empty list returned", "returned the right value but as text").
* Map known wrong plans to messages: `sumTo(4)` returning 6 ("looks like the loop stopped before the last number: the end of `range` is not included"); `sign(0)` returning "positive" ("0 is neither negative nor positive; did you test `=== 0`?"). Each message ends with **one concrete next step**, not a rule recital (R 6.2).
* If a function name or signature is missing: "I looked for a function called `average(a: i32, b: i32): f64` and did not find it. Is it spelled the same? (Compare with the starter, line N.)" instead of the generic `needsFn`.
* Compile errors: keep the code (`OXS-E0xxx`, searchable) but put a **learner sentence first**, include a single "try this", and for semicolons offer an actual fix action; delete the sentence about the button until it exists.
* Tone: never "wrong", report **checks passed n of m** and name the *next unmet subgoal*.
* Traps: keep the translated trap sentences (already good) and add "where" (line) when available.

### D5. Using strictness as a teaching aid (Hedy-like levels)

Suggested "levels of enforcement" (R 4.3, 4.4), implemented in the course page (the same language, different leniency):

| Course level | Syntax shown to the learner | What the page does for the learner |
|---|---|---|
| A (warm-up) | `let`, assignment, output, templates | Auto-adds `;`, shows the variable table live while running |
| B | + `if`/`else`, comparisons, `&&`/`||`/`!` | One new symbol at a time, spoken form beside it |
| C | + `for`/`range`, functions | `;` required but a fix button exists (build it, or remove the claim) |
| D | + types beyond `i32`/`string`/`bool`, `Result`, arrays | full checker |
| E | the rest | full checker |

Specific uses:
* **Mandatory `;`**: a *teaching moment* ("the computer needs to know where one instruction ends") at level C, with an auto-fix; invisible at A and B (Hedy principle 4: defer punctuation).
* **`===` only**: reuse it as a feature (`===` reads "is equal to" and cannot be mistaken for `=`); introduce `=` ("becomes") first, `===` only in W3, and never `==` (the `OXS-E0005` message, then, should be written for this very mistake, linking the spoken form).
* **Types**: start with exactly one number type (`i32`); delay `f64` and `as` to a dedicated lesson (R 5.1); explain "types are labels the checker uses to catch mix-ups".
* **No `any`, exhaustive `switch`**: use the exhaustiveness error as a *good* surprise (adding a case causes the checker to list every `switch` to update) once the learner has written one `switch`.

### D6. What to do with the existing material

* Keep: calculator project, craftsman 3 check design (one check per failure kind), the trap messages, the PL text style (short sentences), the "Try first. Looking is allowed" note.
* Rewrite first (largest harm per effort): 0.3 (split in three), 0.1 (scaffold + false claim + trace), 0.2 (feedback gap + Polish context), the checks' failure messages (D4), move `Result` out of level zero.
* Add: a Parsons task type and a "predict" item type to `grader.mjs`/`lesson.js` (predict = multiple choice or typed answer with immediate reveal, no scoring pressure).

### D7. What to measure

Collect only aggregate, privacy-safe counters in the lesson page (no personal data, no free text; check with the owner and the project's privacy rules first). Each metric addresses a question the literature leaves open for *our* language and audience:

| Metric | Question | Why |
|---|---|---|
| Completion per lesson and median time to first green check | Where do learners stall? | Hedy-style log analysis (R 4.3) |
| Attempts per check; the most common failing check per lesson | Which misconception is live? | R 6.3 |
| Share of runs that fail to compile, by `OXS-E` code, by lesson | Which syntax rule hurts? | Syntax errors dominate novice failures (R 4.3) |
| Predict-item accuracy before/after the lesson | Does the notional machine take hold? | R 1.1 |
| Hint and solution opens before first pass | Is the hint ladder working? | R 2.1 |
| Re-visit rate of earlier lessons | Are the prerequisites sufficient? | R 2.3 |
| A/B (random lesson variant): raw vs enhanced error text | Does our error wording help *our* learners? | R 6.1 (published evidence is mixed) |
| Short post-lesson self-rating (confused / ok / easy) | Cognitive overload | R 2.1 |
| A delayed post-test one week later (3 items: tracing, one-line write) | Retention | R 2.3 |

Also run **5 think-aloud sessions** (one adult, two children of ~11, with an adult present) on a rewritten 0.1-0.3 *before* rewriting the rest: small, cheap and the strongest single method for finding hidden assumptions (R 1.2 evidence base is largely think-aloud work).

## E. Open questions for the owner

1. Is the primary audience children or adults? The recommendations above are cheap if the answer is "adult first, child later"; if it is "child", the Level 0 warm-up and the Polish keyword question become mandatory, and `Result`/generics leave the first levels entirely.
2. May the lesson page collect the aggregate counters in D7?
3. Is an auto-fix button for `;` (and `===` suggested for `==`) wanted on the course page? The current claim in 0.1 is false.
4. Should output strings and identifiers in the PL course be Polish?

## F. Limits of this report

* Mostly abstracts and secondary descriptions of the literature (see tags); only the Hedy paper was read in full. Check each **MEM** item before external quotation.
* The Polish klasy I-III syllabus could not be retrieved; where the `<` `>` signs are first taught is unverified.
* The audit is expert review, not learner data; the "child" verdicts in particular should be validated by watching 2-3 real children.
