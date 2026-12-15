# OxiScript VS Code extension: check in a real window (stage 8.Pub prerequisite)

Date: 2026-12-12. Extension 0.0.76 (`editors/vscode-oxiscript`), VS Code 1.108 (installed), `oxi` built from the same worktree (release profile).

Until now the extension was covered only by unit tests against a mocked `vscode` API. This check starts a **real VS Code** (Electron, extension host, language services, save participants) on a virtual X display (`xvfb-run`), with a throw-away user-data dir and extensions dir, so nothing touches a real screen or a real profile.

## How to run

```text
cd editors/vscode-oxiscript
npm install
OXI_BIN=/absolute/path/to/oxi xvfb-run -a npm run test:integration
```

* `OXI_BIN` (required): absolute path to `oxi`. The runner writes it as `oxiscript.oxiPath` into the throw-away user settings (the setting is machine-scoped, a workspace cannot set it).
* `VSCODE_ELECTRON` (optional): the Electron binary of an installed VS Code; default: the `code` binary next to the `code` command on `PATH` (the `code` command itself is a shell wrapper and cannot be used as the Electron binary). `@vscode/test-electron` (dev dependency, MIT) is used only as the launcher; nothing is downloaded.
* `OXS_IT_ROOT` (optional): scratch directory (default: a new directory in the temp dir; keep the path short, VS Code's IPC socket path has a ~100 character limit). `OXS_IT_SHOTS=<dir>`: also save screenshots of the virtual display (needs ImageMagick `import`).
* Two VS Code runs: `main` (valid `oxiPath`, fixtures created by the suite) and `wrongpath` (`oxiPath` points to a file that does not exist).
* Sources: `test-integration/runTest.js` (launcher), `test-integration/suite.js` (cases, run inside the extension host; plain JS, no framework). Not shipped in the `.vsix`.

## What was tested and the result

| # | Case (real window) | Result |
|---|---|---|
| 1 | Extension is inactive before, activates when an `.oxs` file opens | pass |
| 2a | Language id of `.oxs` is `oxiscript`, registered in `getLanguages()` | pass |
| 2b | Grammar file exists and no load error in the VS Code logs; `language-configuration.json` is live (line comment `//` toggles, `(` auto-closes). Token scopes could not be read: `_workbench.captureSyntaxTokens` does not exist in 1.108 (the code skips that part when absent; the grammar scopes themselves stay covered by `test/grammar.test.js` with `vscode-textmate`) | pass (scopes: see "cannot test") |
| 3 | `oxi check` diagnostics from the unsaved buffer: `OXS-E0005` on `==` (range text is exactly `==`), `OXS-E0004` at the end of the statement, severity Error, source `oxi`; both disappear after the fix | pass |
| 3b | Ranges are right after non-ASCII text (emoji, Polish letters: UTF-16 columns) and in a CRLF file; semicolon inserted on save on an emoji line lands correctly | pass |
| 3c | `;` fix on save in a CRLF file keeps CRLF | pass |
| 4 | Quick fix offered by `executeCodeActionProvider` and by the real lightbulb menu (screenshot: "use `===`", "Add missing semicolons in this file"); applying them fixes the buffer and the diagnostics disappear | pass |
| 4b | "Fix all" source action (`source.fixAll.oxiscript`) applies every safe fix | pass |
| 5 | `oxiscript.semicolons.fixOnSave`: real save (`workbench.action.files.save`) inserts the missing `;` (and nothing else) in the file on disk | pass |
| 5b | `fixOnSave = false` leaves the file alone | pass |
| 5c | `editor.formatOnSave` through `oxi fmt` formats a clean but badly formatted file | pass |
| 6 | Commands `oxiscript.checkNow` and `oxiscript.showOutput` are registered and run; diagnostics stay | pass |
| 7 | All ten snippets (`main mainstate law struct class union result state fn forof`) are offered as completions of kind Snippet; a snippet expands to a file that passes `oxi check` | pass |
| 8 | Wrong `oxiscript.oxiPath`: extension stays active, no diagnostics, repeated saves and both commands do not crash; one warning notification names the path and `ENOENT` (screenshot) | pass |
| 8b | Wrong path: no unhandled rejection / TypeError / `Unexpected SIGPIPE` in the VS Code logs (failed before bug 2 was fixed) | pass |
| 9a | Project (`oxi.toml` in a **subfolder** of the opened workspace) with an imported module: no false diagnostics | pass |
| 9b | Project whose `needs` lacks an imported host module: reported on the entry file (`OXS-E0400`/`E0402`) | pass |
| 9c | Error in an imported module (`util.oxs`) is reported on `util.oxs`, not on `main.oxs` | pass |
| 9d | `needs` order different from `main`'s parameter order: `OXS-E0402`; 9e: fixing the parameter order clears it | pass |
| 10 | `oxiscript.check.on = save`: typing does not check, saving does | pass |

Whole run: 19 cases in the `main` run, 2 in `wrongpath`, about 25 s. Screenshots of the virtual display confirm the red squiggle on `==`, the problem counters, the Quick Fix menu and the warning notification.

Also checked: the `.vsix` (`npm run package`, 11 files, 17 KB) installs with `code --install-extension` into a fresh extensions dir and `--list-extensions` reports `oxiterm.oxiscript@0.0.76`.

## Bugs found and fixed

The extension was in better shape than feared: no functional bug in diagnostics, ranges, quick fixes, save participants or project handling.

1. **Unhelpful "oxi not found" notification.** With a wrong `oxiscript.oxiPath` the warning said only "the `oxi` command was not found" and did not name the configured path or the reason (`ENOENT`, `EACCES`, ...), so a user with a typo in the path could not see it. Fixed in `src/extension.ts` (`warnMissing`): the message now names the configured value and the error code. Regression test: `test/extension.mock.test.js` ("a missing oxi is reported once, not per save" now asserts path and `ENOENT`).

2. **`Unexpected SIGPIPE` in the extension host with a wrong `oxiscript.oxiPath` that is an absolute path.** `resolveExe` returned an absolute path unchecked, `spawn` failed asynchronously and the extension then wrote the buffer to the stdin of a child that never started; VS Code's extension host logged `Error: Unexpected SIGPIPE` (seen in `renderer.log` of the `wrongpath` run, not catchable by the stdin `error` handler). Fixed in `src/extension.ts` (`resolveExe` now `stat`s and access-checks an absolute path like the PATH lookup does and throws `ENOENT`/`EACCES` before any process is spawned). Regression tests: unit test "resolveExe refuses an absolute path that is missing or not executable" and integration case 8b (fails if the logs contain `Unexpected SIGPIPE`). A screenshot of the fixed run shows the notification naming the path and `ENOENT`.

## Observations (not bugs, not changed)

* Diagnostics for an imported module come from the file on disk: edits in an unsaved `util.oxs` are not seen when checking `main.oxs` (only the active buffer is sent on stdin). Save the module to refresh.
* Silent gap in the multi-file case: the extension shows only diagnostics whose file is the document being checked (case 9c). If `util.oxs` has an error and only `main.oxs` is open, `main.oxs` looks clean although `oxi check` for the project fails; the error appears once `util.oxs` itself is opened. A project-wide check (all files, a "problems in other files" hint) is a possible later improvement.
* The test window shows VS Code's own "All installed extensions are temporarily disabled" banner because the run passes `--disable-extensions` (the extension under test is loaded through `extensionDevelopmentPath`).

## What still cannot be tested headless

* Syntax colours as rendered in a user's theme, and the exact token scopes in the live tokenizer (1.108 has no `captureSyntaxTokens`; the grammar is verified by `test/grammar.test.js`, and the screenshot shows keywords, types and `==` coloured).
* The text of notifications and the Output channel are not readable through the API (the warning was verified from a screenshot only).
* The real lightbulb hover, theme, font and keyboard feel; behaviour on Windows and macOS (path and line-ending handling are covered by unit tests only); the Extensions view / marketplace listing; Remote, WSL and untrusted-workspace prompts (the run disables workspace trust).
* Timing with a very slow disk or a cold `oxi` start on a slow machine (the 1.75 s budget VS Code gives save participants is the thing to watch: on a slow old machine the `;` fix on save may be dropped).

## Install the .vsix in your own VS Code

```text
cd editors/vscode-oxiscript && npm install && npm run package     # writes oxiscript-<version>.vsix
code --install-extension oxiscript-<version>.vsix
```

`oxi` must be on `PATH`, or set `oxiscript.oxiPath` (User settings, absolute path; workspace settings are ignored by design). Reload the window, then uninstall with `code --uninstall-extension oxiterm.oxiscript`.

### Manual checklist (about 5 minutes)

1. Open a folder, create `a.oxs`; the status bar language says "OxiScript"; keywords, types, numbers with suffixes (`200u8`) are coloured.
2. Type `export function f(a: i32, b: i32): bool { return a == b }`: squiggle under `==` (`OXS-E0005`) and at the end (`OXS-E0004`); hover shows the message and code; the Problems panel lists both.
3. Lightbulb (Ctrl+.) on `==`: "use `===`"; on the end: "Add missing semicolons in this file"; apply one, problems update.
4. Save: the missing `;` appears, the file is formatted.
5. Command palette: "OxiScript: Check this file now" and "OxiScript: Show output" work.
6. Type `main` + Tab: the snippet expands.
7. Set `oxiscript.oxiPath` to a wrong path: one warning naming that path, with an "Open settings" button; no error popups on further saves.
8. A project folder with `oxi.toml` and two files: errors in the imported file appear in that file, not in the entry file.
