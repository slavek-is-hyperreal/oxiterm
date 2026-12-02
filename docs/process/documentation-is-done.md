# Documentation is part of done

Owner request 2026-12-02, after an audit found a stage section saying "todo" while the status table said "done" (and the reverse), a status written into the wrong stage block, and a section 4 that still listed branches merged six days earlier. A stage is not finished until its documents say what the code does.

## The rule

A stage (or a slice of a stage) merges to `main` only together with these edits, in the same merge:

1. **Status table.** The row in `docs/roadmap/oxiscript.md` section 3.1 or `docs/roadmap/oxiui.md` (status table): status word, and the Merged cell as `YYYY-MM-DD, <7-hex hash of the merge commit>`. A commit cannot contain its own hash, so the flow is: on the stage branch (and in its gate run) the row stays `in-progress`; after the merge a docs commit sets `done` and `YYYY-MM-DD, <hash of the merge commit>`, and it is pushed together with the merge, never "later". `check-docs.mjs` fails a `done` row without a hash.
2. **Stage section.** The heading's `(status ...)` and the `Status:` line of the same block. `scripts/check-docs.mjs` fails when they disagree with the table. A section may carry more detail than the table, never a different status word.
3. **Done and in-progress lists.** Section 3 (Done) of the roadmap, section 4 (In progress) and the "Full order" list of `oxiscript.md` section 5.1: a finished stage leaves the in-progress list.
4. **CHANGELOG.md.** An entry under `## Unreleased` for every change a user can see (a language rule, a flag, a code, a capability, a page element). The top released heading must equal the crate version (`check-docs.mjs`).
5. **User documents the change touches:** `docs/oxiscript/{grammar,abi,std,ir,contracts}.md`, `llms.txt`, `AGENTS.md` (edit `oxiscript/oxiscript-cli/templates/common/AGENTS.md` and run `python3 -I oxiscript/oxiscript-cli/tools/sync_docs.py`), `SCHEMA.md`, `docs/thtml-reference.md`, `docs/tcss-reference.md`, `docs/ARCHITECTURE.md`, the skills in `.claude/skills/`, the public roadmaps `docs/roadmap/public/**` in English and Polish (a new stage needs a row in both).
6. **Reason codes.** A new code is in `oxiscript-abi/registry/codes.txt` and has a test that triggers it (append-only). A code named in a document but not yet emitted is allowed only with a line in `scripts/check-docs.allow` that says which stage will emit it.
7. **Links.** Every repo path in backticks and every relative link you add exists; `check-docs.mjs` checks both.
8. **Stage notes.** `docs/stages/<stage>/` is history. Index the new directory in `docs/stages/README.md` and record a BAD ACTOR round in `docs/stages/bad-actor-rounds.md`.

When the code and a document disagree, the code is right until the owner says otherwise (O-18): fix the document, or, if the code breaks a recorded decision, do not change the code; write the question for the owner.

## Checks

* `node scripts/check-docs.mjs` (under 1 second, no network): roadmap statuses, reason codes, paths and anchors, public roadmap ids, CHANGELOG against the crate version. It runs in `ci.yml` (job `audit`) and `gate.yml` (job `licences`), so a merge gate is red when a document drifted. Run it before every push of a docs or stage change.
* `scripts/check-docs.allow` lists the exceptions as `check|needle|reason`. A reason is mandatory; an entry that no longer matches anything is itself a finding, so the list cannot rot.
* `cargo test -p oxiscript-cli` compiles every `oxs` block of `AGENTS.md`, the skill, `llms.txt`, `differences-from-ts.md` (EN and PL), `std.md` and the page-script example of `thtml-reference.md`.
* `sites/build.mjs` builds the roadmap pages from the same tables and fails on a missing public row; `check-docs.mjs` repeats the id comparison so a pull request without a site build also fails.

## BAD ACTOR brief

Every brief for a BAD ACTOR round (`docs/stages/bad-actor-rounds.md`) contains these two lines:

* "Docs match code: list every statement in the documents named in the stage (roadmap section, user docs, CHANGELOG, `llms.txt`, skill) that the code contradicts or does not implement. A false statement in a document is a finding of severity medium."
* "Run `node scripts/check-docs.mjs`; a failure is a finding."

## Planned: weekly drift review

Proposed 2026-12-02, not created (owner decides): see the last section of `docs/process/doc-audit-2026-12-02.md`.
