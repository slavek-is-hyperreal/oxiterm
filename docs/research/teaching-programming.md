# Teaching programming to complete beginners: a literature review for the OxiScript course

Status: research note, 2026-11-30. Companion: `docs/research/course-audit-8w2.md` (audit of the current lessons and recommendations).

## 0. How to read this document

### Evidence scale (used everywhere below)

| Tag | Meaning |
|---|---|
| **E1** | Meta-analysis or systematic review of many studies. |
| **E2** | Controlled or quasi-experimental study (randomised or matched groups, measured outcomes). |
| **E3** | Observational or large-scale log analysis, surveys, interviews, think-alouds. |
| **E4** | Design rationale, theory or practitioner experience (a coherent argument, little or no controlled data). |

### Reading status (honesty about what I actually read)

My tooling returned summaries rather than page images, so almost every source below is marked one of:

* **FT** = full text read (here: only the Hedy 2020 paper, plus the repository files audited elsewhere);
* **AB** = abstract / bibliographic record / several independent secondary descriptions read, full text not read;
* **MEM** = cited from my background knowledge, link or exact figures not re-verified in this session. Treat these as "check before quoting".

Numbers that I could only see in press releases are deliberately left out. Where a claim is **MEM** the section says so. Nothing here should be quoted in public material before the primary text is opened.

## 1. Notional machines and misconceptions

### 1.1 A beginner needs a model of "what the computer does", and it must be taught
* **Finding.** A *notional machine* is the simplified, idealised computer that the learner's mental model should match: "what happens when this line runs". Du Boulay named the idea in 1986 and listed what is hard to learn: orientation, the machine itself, notation, structures, pragmatics. Sorva's 2013 review concludes that the notional machine is a major source of difficulty and that instructors should make it an *explicit learning goal*, not leave it to be inferred from examples. Learners hold several, often conflicting, models of the same construct.
* **Evidence.** E1-ish (a review of the literature, Sorva) over E3 studies; **AB**.
* **Sources.** Sorva, "Notional Machines and Introductory Programming Education", ACM TOCE 13(2), 2013, <https://doi.org/10.1145/2483710.2483713>. du Boulay, "Some difficulties of learning to program", J. Educational Computing Research 2(1), 1986 (**MEM**, no link found). Duran, Sorva, Seppälä, "Rules of Program Behavior", ACM TOCE 2021, <https://acris.aalto.fi/ws/portalfiles/portal/76041477/Rules_of_Program_Behavior.pdf> (**AB**: a proposal for how to *describe* a notional machine as a small set of explicit rules a learner can apply).
* **For us.** The course never states a model of execution ("the computer reads from top to bottom, one line at a time, and keeps a table of named values"). We should write that table down once (a *variable table*) and use it in every trace. Rules of Program Behavior suggests writing the rules as a short list the learner can check a program against.

### 1.2 The catalogue of novice misconceptions
* **Finding.** Reviews of novice errors repeatedly find the same families: (a) *variables*: a variable as a box holding all values it ever had, or as a mathematical unknown; assignment `a = b` read as a symmetric equation or as moving the value rather than copying; (b) *sequence*: believing the computer looks ahead or acts on all lines at once; (c) *conditions*: believing `if` is a guard that is re-checked throughout its body, `and`/`or` read as in everyday speech; (d) *loops*: off-by-one, the loop variable keeping its value, believing the condition is checked continuously; (e) *functions*: confusing printing with returning, parameter vs argument, a call "remembering" its previous call; (f) *references vs values*; (g) *the "superbug"*: the belief that the computer understands what you *meant* (Pea).
* **Evidence.** Qian and Lehman: review, E1/E3, **AB**. Pea 1986 "Language-independent conceptual bugs in novice programming" (**MEM**). Swidan, Hermans, Smit (ICER 2018): questionnaire on 11 known misconceptions with school pupils learning Scratch, E3, **AB**; I could not retrieve its ranking of the most common ones, and one TU Delft thesis (a *different* study, 64 pupils) reports "assignment works in the opposite direction" as the most common (56%). Grover and Basu (SIGCSE 2017): middle-school pupils show misconceptions about variables, loops and **Boolean operators**, E3, **AB**.
* **Sources.** Qian, Lehman, "Students' Misconceptions and Other Difficulties in Introductory Programming: A Literature Review", ACM TOCE 18(1), 2017, <https://doi.org/10.1145/3077618>. Swidan, Hermans, Smit, "Programming Misconceptions for School Students", ICER 2018, <https://doi.org/10.1145/3230977.3230995>. Grover, Basu, "Measuring Student Learning in Introductory Block-Based Programming: Examining Misconceptions of Loops, Variables, and Boolean Logic", SIGCSE 2017, <https://doi.org/10.1145/3017680.3017723>.
* **For us.** The owner's complaint is supported: Boolean operators and variables are two of the three areas where even *middle-school pupils who already use a block language* show misconceptions. Each of our lessons must name the likely misconception and contain one item that *exposes* it (a prediction question whose natural wrong answer reveals it).

### 1.3 Mental-model aptitude tests are not a safe foundation
* **Finding.** The "camel has two humps" claim (Dehnadi and Bornat, 2006) that a pre-test of assignment mental models predicts who can learn programming did not replicate and was retracted by its own author in 2014. Do not use it for placement.
* **Evidence.** Retraction, **MEM**. Source: Bornat, "Camels and humps: a retraction", 2014 (**MEM**, no link found).
* **For us.** Do not build a "readiness test"; use formative checks inside lessons instead.

### 1.4 Teach the right metaphor for a variable
* **Finding.** The "variable = box" metaphor is the common default and is not harmless: it hides that assigning *overwrites* the old value and that reading *copies* it. Comparative classroom work on metaphors exists (an Open University / Dutch line of work "Thinking out of the box: comparing metaphors for variables"), but I did not read it. The strong, consistent recommendation from the notional-machine literature is a *drawn, stepwise model* (a table with one row per variable, the old value crossed out).
* **Evidence.** E3/E4, **AB** (title and abstract record only).
* **Source.** <https://research.ou.nl/en/publications/thinking-out-of-the-box-comparing-metaphors-for-variables-in-prog/>
* **For us.** Keep the friendly box language if wished, but add the trace table and show `lives = lives - 1` explicitly as "take the current value, subtract one, store it back (the old value is gone)".

## 2. Instructional design for novices

### 2.1 Worked examples, faded examples, cognitive load
* **Finding.** Novices learn more efficiently from studying worked solutions than from solving the equivalent problems; as expertise grows the advantage reverses (*expertise reversal*). Instruction that offers little guidance is less effective and efficient for novices (Kirschner, Sweller, Clark 2006, a contested position; critics say "problem-based" approaches can be structured). Practical consequence: worked example, then a partly completed example (*faded*), then a full problem.
* **Evidence.** E1/E2 in the general learning sciences (many controlled studies), **AB** for the sources I opened; the Kirschner et al. paper is an argued position (E4) with a vigorous debate (a 2023 exchange with De Jong et al. is listed in the results).
* **Sources.** Kirschner, Sweller, Clark, "Why minimal guidance during instruction does not work", Educational Psychologist 41(2), 2006, <https://www.aft.org/sites/default/files/GuidedInstruction.pdf>. Sweller, van Merriënboer, Paas, "Cognitive architecture and instructional design" (**MEM**). Kalyuga et al. on expertise reversal (**MEM**).
* **For us.** The current lessons give a worked example in prose and then ask for 3-4 *from-scratch* completions with an answer hint. A fading ladder (fully worked, 1 gap, 2 gaps, write) is missing.

### 2.2 Subgoal labels
* **Finding.** Naming the *purpose* of each step group in a worked example ("Subgoal: initialise an accumulator", "Subgoal: loop over the items", "Subgoal: report the result") improves transfer to new problems and, in a full-semester CS1 study, reduced withdrawal and failure; student-generated labels with feedback also work.
* **Evidence.** E2 (several controlled experiments, including a semester-long one); **AB** (search record, teacher-training paper, Morrison/Margulieux/Guzdial 2015, Margulieux/Morrison/Decker 2020).
* **Sources.** Margulieux, Catrambone, Guzdial, "Subgoal-labeled instructional material improves performance and transfer in learning to develop mobile applications" ICER 2012 (**MEM**). Morrison, Margulieux, Guzdial, "Subgoals, Context, and Worked Examples in Learning Computing Problem Solving", ICER 2015 (**AB**). Margulieux, Morrison, Decker, "Reducing withdrawal and failure rates in introductory programming with subgoal labeled worked examples", Int. J. STEM Education 7, 2020, <https://link.springer.com/content/pdf/10.1186/s40594-020-00222-7.pdf> (**AB**).
* **For us.** Every solved example in a lesson gets 2-4 labelled steps. The same labels name the checks ("Subgoal 2 of 3 passes").

### 2.3 Read, trace, then write
* **Finding.** The relationship between skills is a hierarchy: beginners who cannot trace code are very unlikely to write it. In the original multi-institution study, tracing iterative code and *explaining in English* sat below writing; tracing alone explained only about 15% of variance in a code-writing score (so it is necessary-ish, not sufficient). Replications mostly agree; a later replication raised methodological concerns. A theory-of-instruction study found that teaching *tracing* and *template use* as explicit skills before problem-solving improved completion, error rate and post-test understanding.
* **Evidence.** E3 (Lopez et al. 2008, replicated) and E2 mixed-methods (Xie et al. 2019, small). **AB** for both.
* **Sources.** Lopez, Whalley, Robbins, Lister, "Relationships between reading, tracing and writing skills in introductory programming", ICER 2008, <https://opus.lib.uts.edu.au/handle/10453/10806>. Xie, Loksa, Nelson, Davidson, Dong, Kwik, Tan, Hwa, Li, Ko, "A theory of instruction for introductory programming skills", Computer Science Education 29(2-3), 2019, <https://doi.org/10.1080/08993408.2019.1565235>. (I could not confirm a separate SIGCSE 2018 paper on an explicit tracing strategy; do not cite one.)
* **For us.** Lesson template must contain a *predict/trace* step before every "write" step. See the audit: no current lesson contains one.

### 2.4 PRIMM, Use-Modify-Create
* **Finding.** PRIMM (Predict, Run, Investigate, Modify, Make) structures a lesson around reading before writing. Teachers in the evaluation report it helpful (47% "very helpful", 80% plan to use it, from one search summary); a follow-up found it works well for single-statement problems but pupils struggled at *Make* for multi-statement ones, which led to the PRIDAM variant that adds Decompose and Arrange (i.e. a Parsons-style step). Use-Modify-Create is the older sibling: first use a working program, then change it, then create.
* **Evidence.** E3 (teacher surveys, classroom action research), E4 for the model. **AB**.
* **Sources.** Sentance, Waite, Kallia, "Teaching computer programming with PRIMM: a sociocultural perspective", Computer Science Education 2019 (**MEM**), and Sentance, Waite, "PRIMM: Exploring pedagogies for learning to program in primary schools" (**MEM**); evaluation pointer: <https://core.ac.uk/download/386104044.pdf> (**AB**). Lee et al., "Computational thinking for youth in practice", ACM Inroads 2011 (Use-Modify-Create) (**MEM**).
* **For us.** Adopt PRIMM as the lesson skeleton, and insert a Parsons/arrange step between Modify and Make (section 2.5).

### 2.5 Parsons problems
* **Finding.** Reordering shuffled lines of a correct solution is faster than writing or fixing code and gave the same learning gain on later tests in a CS1 comparison, with less frustration. It practises plan structure without syntax.
* **Evidence.** E2 (Ericson, Margulieux, Rick 2017), **AB** via secondary descriptions; the paper itself was not read.
* **Source.** Ericson, Margulieux, Rick, "Solving Parsons problems versus fixing and writing code", Koli Calling 2017, <https://doi.org/10.1145/3141880.3141895>.
* **For us.** A cheap new grader task type: "put these lines in order" with distractors. It removes typing and `;` from the first encounters with loops and `switch`.

### 2.6 Productive failure and the child caveat
* **Finding.** Attempting a problem *before* receiving the explanation can beat instruction-first for conceptual understanding; the meta-analysis (53 studies, 166 comparisons) reports that the benefit holds more for secondary and undergraduate learners than for **primary-school** pupils, plausibly because primary pupils lack enough prior knowledge to generate useful attempts. Press reports give inconsistent effect sizes; I do not quote one.
* **Evidence.** E1 (Sinha, Kapur 2021), **AB**; mostly maths and science, not programming.
* **Source.** Sinha, Kapur, "When Problem Solving Followed by Instruction Works: Evidence for Productive Failure", Review of Educational Research, 2021, <https://doi.org/10.3102/00346543211019105>.
* **For us.** Use "try first, see what happens" only for short, safe exploration (Investigate step) and for adult/teen track; for ages 10-12, give a worked example first. Never use failure-first on a *syntax rule*.

### 2.7 Plan composition and the Rainfall problem
* **Finding.** Soloway's Rainfall problem (average the non-negative numbers before a sentinel, with several concerns interleaved) was a long-standing test of whether novices can *compose plans* (running total, counter, guard, loop). A large fraction of CS1 students fail it even after a course; the functional-style teaching reported by Fisler gets better results. The difficulty is composition of familiar parts, not each part.
* **Evidence.** E3, across many replications; **AB**.
* **Sources.** Fisler, "The Recurring Rainfall Problem", ICER 2014 (**AB**). Seppälä, Sorva, Ala-Mutka et al. 2015 "Do we know how difficult the Rainfall problem is?" (appears in results, <https://www.curriculumonline.ie/getmedia/8bb01bff-509e-48ed-991e-3ab5dad74a78/Seppletal-2015-DoweknowhowdifficulttheRainfallProblemis.pdf>; **AB**). Soloway 1986 "Learning to program = learning to construct mechanisms and explanations" (**MEM**).
* **For us.** `countThrees`, `wordCount`, `totalScore` and the calculator are plan-composition tasks. They need an explicit *plan names* step (counter, accumulator, filter) before the learner writes them (subgoal labels, 2.2) and hints that name the plan, not the code.

## 3. Teaching children

### 3.1 Constructionism, tinkering, low floor/high ceiling
* **Finding.** Papert's Logo/constructionism argues children learn by *building something they care about* with a concrete, immediately responsive medium. Scratch's design goals: low floor, high ceiling, wide walls; tinkerable, meaningful, social. Scratch removes syntax errors altogether, which is a design decision, not just a convenience.
* **Evidence.** E4 (Papert), E3 (Scratch usage data, case studies). **AB** for the Scratch article, **MEM** for Mindstorms.
* **Sources.** Resnick et al., "Scratch: Programming for All", CACM 52(11), 2009, <https://web.media.mit.edu/~mres/scratch/scratch-cacm.pdf>. Papert, *Mindstorms*, 1980 (**MEM**).
* **For us.** Our reference points are sums, remainders, text counting: tasks a child will not care about. A child track needs *visible, playful outputs* (a robot, a drawing, a story, a creature that gets hurt when `lives` hits 0), and results shown immediately after Run.

### 3.2 Age-appropriate abstraction
* **Finding.** The Hedy author targets "novices from about age 11, who exert limited cognitive load on reading natural language and are old enough to reason at the formal operational stage" (read in full text). ScratchJr work (Bers) targets ages 5-7 with sequencing, repeat, and event programming rather than variables and conditions; studies there report learning of sequencing and loops and a progression across kindergarten to second grade, but I did not read the figures.
* **Evidence.** E4/E3; **FT** for Hedy; **AB** for ScratchJr.
* **Sources.** Hermans, "Hedy: A Gradual Language for Programming Education", ICER 2020, <https://www.hedy.org/research/Hedy_A_Gradual_Language_for_Programming_Education_2020.pdf> (**FT**). Strawhacker, Bers, "What they learn when they learn coding: investigating cognitive domains and computer programming knowledge in young children", Educational Technology Research and Development 2019, <https://sites.bc.edu/devtech/wp-content/uploads/sites/181/2019/09/Strawhacker_et_al-2019-Educational_Technology_Research_and_Development-2.pdf> (**AB**).
* **For us.** Variables and conditions are plausible for ~11-12; typed generics (`Result<i32, string>`, `Map<string, i32>`) and the value/reference distinction are formal-operational and are not suitable for ages 10-12 as currently written.

### 3.3 Maths prerequisites in Poland (checked against the official core curriculum, klasy IV-VIII)
Checked page: <https://zpe.gov.pl/podstawa-programowa/szkola-podstawowa/matematyka> (the page covers only klasy IV-VIII; I could not obtain the klasy I-III text, so the grade at which the signs `<` `>` `=` are first taught remains **unverified**). The 2026 curriculum reform may change wording.

| Topic our lessons assume | What the klasy IV-VIII page says | Where it appears |
|---|---|---|
| comparing natural numbers | requirement I.3 "porównuje liczby naturalne" | klasy IV-VI (the symbols themselves are taught earlier, **unverified**) |
| `<=` / `>=` and inequalities | X.1 "sets satisfying conditions like x >= 1,5" | klasy VII-VIII |
| negative numbers | III.1-III.5: integers, number line, absolute value, comparison | klasy IV-VI block III (taught in klasa VI) |
| division with remainder | II.15 write a = b*q + r, 0 <= r < b | klasy IV-VI (klasa IV) |
| decimal fractions | IV.6-IV.11, V.2 | klasy IV-V; and the **Polish decimal separator is a comma**, so `2.5` and `100.0` are visually foreign |
| "for all x" / universal quantifiers, sets, implication | not in the primary curriculum | secondary school |

* **Evidence.** Primary source (official document), **FT** of the extracted requirements via a page-extraction tool, not read in the original PDF.
* **For us.** `≤` appears as notation in klasy IV-VI but inequalities as a topic only in klasy VII-VIII, so do not assume `<=`/`>=` as active knowledge for 10-12-year-olds; negative numbers (used in `sign()`) are a klasa VI topic; the `"for all"` wording in the laws lesson is out of reach for children. Mixed `i32`/`f64` conversions need a note on `.` versus `,`.

### 3.4 Block-based versus text
* **Finding.** In a 5-week quasi-experiment, high-school pupils learning in a block-based environment gained more on content assessments in the introductory part than those using an isomorphic text version, and later transition to a text language showed no significant disadvantage.
* **Evidence.** E2 (quasi-experiment), **AB**.
* **Source.** Weintrop, Wilensky, "Comparing Block-Based and Text-Based Programming in High School Computer Science Classrooms", ACM TOCE 18(1), 2017, <https://ccl.northwestern.edu/2017/a3_weintrop_wilensky.pdf>.
* **For us.** If a child track exists, either a block-ish interaction (drag lines in Parsons tasks, fill-in slots) or a *much smaller text subset* (the Hedy route, section 4.3) is justified.

### 3.5 Reading level and language
* **Finding.** Hedy offers localised keywords because reading English keywords is a barrier for children whose first language is not English; the user study with 39 seventh graders found children appreciated the gradual levels and wanted fewer syntax errors and translated keywords.
* **Evidence.** E3 (user study, **AB** via a secondary summary of Gilsing, Pelay, Hermans 2022).
* **Source.** <https://research.vu.nl/en/publications/design-implementation-and-evaluation-of-the-hedy-programming-lang/>
* **For us.** Our PL lessons keep English identifiers, output text (`Lives left: `) and keywords. For a child this adds an English-reading load on top of the programming load. Options: Polish example identifiers and output texts at least (cost: zero), Polish keywords (a language feature, expensive).

## 4. Teaching adult beginners

### 4.1 Guzdial's learner-centred design
* **Finding.** Adults and adolescents who are *not* going to be professional programmers want to use computing for something they care about (their data, their job, art). Guzdial argues for context-based, usable introductory computing ("media computation"), worked examples with subgoals, and attention to *who the learner is*. Computing education is not a smaller version of professional training.
* **Evidence.** E4 with E2/E3 support (the author's own and others' studies). **MEM** (book, no link).
* **Source.** Guzdial, *Learner-Centered Design of Computing Education: Research on Computing for Everyone*, Morgan and Claypool, 2015.
* **For us.** Adult learner persona needed: "never programmed, wants to automate something". Tasks about Fahrenheit and vowels do not give a reason to care.

### 4.2 The Programmer's Brain; reading aloud
* **Finding.** Hermans argues from cognitive science that code is read through working memory, long-term memory and chunking: novices need *vocalisable* code (an identifier you can say, a sign you can read aloud) because reading aloud helps remembering. Her group studied children reading code aloud and found that operators like `==` and punctuation like `:` hinder vocalisation.
* **Evidence.** E4 (book), E3 (Swidan and Hermans 2019 study with children, **MEM**, not opened); the Hedy paper cites the vocalisation finding (**FT**).
* **Sources.** Hermans, *The Programmer's Brain*, Manning, 2021 (**MEM**). Hedy paper design principle 4 (**FT**).
* **For us.** Teach each symbol with its **spoken form** ("`===` is read 'is equal to'", "`&&` is read 'and'", "`||` is read 'or'", "`!` is read 'not'", "`%` is read 'remainder'"), and include a "read it aloud" step.

### 4.3 Hedy: gradual levels as a model for a strict language
* **Finding (full text read).** Hedy starts with a language with *no* syntactic elements (no brackets, colons, indentation) and changes the syntax level by level until learners are writing Python. Design principles (quoted from the paper): (1) concepts are offered at least three times in different forms; (2) the initial offering of a concept is the simplest form; (3) only one aspect of a concept changes at a time; (4) brackets and colons are deferred to the latest moment; (5) new forms are interleaved between concepts, spaced repetition; (6) at every level it is possible to create simple but meaningful programs. Equality arrives at the end: *Level 13: `is` becomes `=` and `==`*. Evaluation: 9714 programs, 12.2% had an error; errors dominated by syntax (misspelled keywords, wrong quotes, multi-line commands). Prior research cited in the paper: syntax errors in 73% of weak students' submissions and 50% of the best (Denny), and the Stefik result that C-style languages were not significantly easier for novices than a language with random keywords.
* **Evidence.** E3 (log analysis of 9714 programs, exploratory, no control group), plus E4 design rationale. Later user studies: 39 seventh graders, 12 hours, levels 1-6 (**AB**); a 2024 undergraduate study found comparable performance with Hedy versus without, i.e. *no demonstrated advantage* for adults, only appreciation (**AB**).
* **Sources.** <https://www.hedy.org/research/Hedy_A_Gradual_Language_for_Programming_Education_2020.pdf> (**FT**); <https://research.vu.nl/en/publications/design-implementation-and-evaluation-of-the-hedy-programming-lang/> (**AB**).
* **For us.** A *gradual* OxiScript is feasible as **levels of enforcement**, not as a second language: e.g. level A hides semicolons (auto-inserted) and shows only `let`/`print`-style programs; level B enables functions, and so on (see audit, section C). The adult evidence says: do not expect a measurable performance gain, expect lower frustration.

### 4.4 Syntax as a barrier (and why we should be careful)
* **Finding.** In a randomised experiment, novices using Perl or Java did no better than novices using a language with randomly generated keywords; Python, Ruby and Quorum did better. Syntax choices matter for novices and should be tested, not assumed.
* **Evidence.** E2, **AB**.
* **Source.** Stefik, Siebert, "An Empirical Investigation into Programming Language Syntax", ACM TOCE 13(4), 2013, <https://doi.org/10.1145/2534973>.
* **For us.** `===`, mandatory `;`, backtick templates and `=>` are C-family-style forms; the course should introduce them one at a time with a spoken form.

### 4.5 Python first or Java first
* **Finding.** Teaching a simpler language first does not appear to harm later learning of a harder one (Mannila: eight pupils, Python then Java; Enbody: Python as preparation for C++), which supports a gradual or two-stage path.
* **Evidence.** E3, small samples. The quoted results are from the Hedy paper's related work (**FT** of the *citation*, **AB** of the originals).
* **For us.** Reasonable to start with a subset of OxiScript.

## 5. Strict and typed languages for beginners

### 5.1 Types: help or barrier
* **Finding.** I found no strong controlled evidence that *static typing* helps or harms absolute beginners; the evidence is mostly design rationale and observation. For Rust, learner studies (Stack Overflow questions, a 101-person survey, an ownership inventory with 36 learners) show the borrow checker and lifetimes as the main obstacle and that learners struggle to connect static rules with dynamic behaviour; the OxiScript analogue is the type rules for numbers (`i32` vs `f64`, `as`).
* **Evidence.** E3, **AB**.
* **Sources.** Zhu et al., "Learning and programming challenges of Rust: a mixed-methods study", ICSE 2022, <https://par.nsf.gov/servlets/purl/10321050>. Crichton, Gray, Krishnamurthi, "A Grounded Conceptual Model for Ownership Types in Rust", <https://arxiv.org/pdf/2309.04134>.
* **For us.** Types are most useful to a beginner when an error says *what was expected and what was found*, and are most harmful when the learner must learn the *type system's* rules (`as` precedence, widening exceptions) before the program idea. Postpone number-type mixing (the `i32`/`f64` boundary) to a lesson of its own, after at least a few typed lessons with only one number type.

### 5.2 How to Design Programs and the design recipe
* **Finding.** HtDP gives beginners an explicit *design recipe*: write the signature and purpose, write examples (tests), write a template, then the body, then run the tests. It addresses SICP's lack of an explicit methodology. The authors state that writing the body is the creative step and no recipe can automate it. Evidence of effectiveness: limited; I found no controlled outcome study in this session.
* **Evidence.** E4; **AB**.
* **Sources.** Felleisen, Findler, Flatt, Krishnamurthi, *How to Design Programs*, <https://htdp.org/>; "The Structure and Interpretation of the Computer Science Curriculum", J. Functional Programming 14(4), 2004, <https://www.cambridge.org/core/services/aop-cambridge-core/content/view/49C3FE2372A32C9B27BD60767F8CB05C/S0956796804005076a.pdf/the-structure-and-interpretation-of-the-computer-science-curriculum.pdf>.
* **For us.** Our lessons already supply the signature and purpose in comments. Add the missing steps: *examples first* (the check expectations as a visible table) and a *template* for loops/switch (subgoals).

### 5.3 Elm and the error-message tradition
* **Finding.** Elm's compiler messages (no source link found; see <https://elm-lang.org/news/compiler-errors-for-humans>, **MEM**) are written in first person, name the problem in plain words, show the code and give a hint; this is design practice, not studied in controlled experiments here. See also 6.1.
* **Evidence.** E4; no source opened. (MEM.)

## 6. Feedback, error messages and automated assessment

### 6.1 Enhanced compiler error messages: mixed evidence
* **Finding.** Becker's 2016 Java study reported fewer errors in the enhanced-message group; Denny et al. 2014 found that enhancing syntax error messages appeared ineffectual; the ITiCSE 2019 working group (Becker et al.) surveyed 300+ papers and extracted guidelines classed by type of supporting evidence. Net: improved messages are *not* a guaranteed win; their effect depends on whether learners read them and whether the message is actionable.
* **Evidence.** E2 (Becker 2016, Denny 2014) with opposite results; E1-style review for the working group. **AB**.
* **Sources.** Becker et al., "Compiler Error Messages Considered Unhelpful: the Landscape of Text-Based Programming Error Message Research", ITiCSE WG 2019, <https://iticse19-wg10.github.io>. Denny, Luxton-Reilly, Carpenter, "Enhancing syntax error messages appears ineffectual", ITiCSE 2014, <https://doi.org/10.1145/2591708.2591748>. Marceau, Fisler, Krishnamurthi, "Mind your language: on novices' interactions with error messages", Onward! 2011 (**MEM**).
* **For us.** Do not expect friendlier compiler text alone to fix problems; combine it with a *where to look + what to try next* action and with the cause named in the learner's own vocabulary. Measure it (section C of the audit).

### 6.2 What makes feedback useful
* **Finding.** Feedback is most effective when it answers three questions: where am I going, how am I going, where to next; feedback about the *task or the process* works better than feedback about the *person*; and its effect depends on the learner receiving enough information to act. In automated programming feedback, systematic reviews find that tools mostly give *what is wrong* (test failure) and much less often *how to fix* or *what to learn next*.
* **Evidence.** E1 (Hattie, Timperley 2007, a synthesis of meta-analyses; Keuning et al. 2018 systematic review of automated feedback generation). **MEM**.
* **Sources.** Hattie, Timperley, "The Power of Feedback", Review of Educational Research 77(1), 2007, <https://doi.org/10.3102/003465430298487>. Keuning, Jeuring, Heeren, "A Systematic Literature Review of Automated Feedback Generation for Programming Exercises", ACM TOCE 18(1), 2018, <https://doi.org/10.1145/3231711>.
* **For us.** Each failing check should say: what was asked, what your function returned (with the argument), the *difference* in plain words, and one next step; never only "should be X". See audit section C.

### 6.3 Test failures expose misconceptions
* **Finding.** Choosing test inputs that separate the correct plan from the natural wrong plan (e.g. `sumTo(0)`, `range` off-by-one) turns the auto-grader into a misconception detector: each distractor result maps to a specific message.
* **Evidence.** E4 (design practice; item-level misconception work such as Grover and Basu relies on the same idea). 
* **For us.** Map each failing check to a likely misconception and message (audit, section C).

## 7. Summary table: ten most useful findings

| # | Finding | Strength | Section |
|---|---|---|---|
| 1 | Make the notional machine an explicit learning goal; use a variable table | E1/E3 | 1.1 |
| 2 | Boolean operators, variables, loops are misconception hot spots even for middle-schoolers | E3 | 1.2 |
| 3 | Reading/tracing precedes writing; do not start with write-from-scratch | E3 | 2.3 |
| 4 | Worked examples with subgoal labels beat problem solving for novices | E2 | 2.1, 2.2 |
| 5 | PRIMM/Parsons as the lesson skeleton, with an Arrange step | E2/E3 | 2.4, 2.5 |
| 6 | Productive failure weaker for primary-school children | E1 | 2.6 |
| 7 | Hedy: one syntactic change at a time, `=`/`==` last, each concept three times | E3/E4 | 4.3 |
| 8 | Vocalisable code: teach each symbol with its spoken form | E4/E3 | 4.2 |
| 9 | Error-message enhancement is not a guaranteed fix: evidence mixed | E2 | 6.1 |
| 10 | Feedback must say where to go next, not only what is wrong | E1 | 6.2 |
