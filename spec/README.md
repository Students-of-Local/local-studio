# Local Studio spec

What must be true of Local Studio, and the check that makes a wrong build fail.

The first version of these files was written before the code. This version is corrected against what was then built: every row cites the check as it stands on the branch named under Where the code is, and a row whose check no wrong build fails was removed and its behavior listed under Unchecked. Nothing below was decided by changing a check to fit the text.

## Laws

The owner confirmed all four on 2026-12-07. Each is one thing meant to be true of the whole product. Every requirement row serves exactly one of them; the gate rows in `gate.md` enforce rows and serve no law of their own.

| Law | Statement | Status today |
| --- | --- | --- |
| L1 Truth | What the app shows about a session, a repository or an engine is what the Eukhe daemon, git or that engine itself reports, within a stated bound. Neither the core nor a GUI holds a view of its own that disagrees, so both GUIs show the same state: every decision is made once in `core/` and a GUI only draws `Update`s. | Checked for sessions, the Active list, git, the Local page, the run report (CNV6) and tool screenshots (CU2 in `computer-use.md`). That the two GUIs agree is checked only by types, and two texts are copied by hand into both (Unchecked). |
| L2 Durability | No user work is lost when a GUI or the core dies, quits or restarts: a running turn keeps running, nothing is replayed, and everything the user set up is still there. | Checked for a quit mid-turn and for restarts. A core crash (`SIGKILL`) is unchecked, and so is a known Eukhe issue: a session worker can outlive a force-stopped daemon (Unchecked). |
| L4 Provenance | Every byte the app downloads or executes is verified against a hash committed in this repo. | True only for the bundled Eukhe when an app is built (REL3 in `release.md`, branch `eukhe-hash`). Not true for an `eukhe.sha256` written by hand in the commit that moves the pin (the gate rejects every other change to it, `gate.md` G3), for `EUKHE_BIN` at run time, for the binary a smoke is handed, or for the controller's two downloads. Release assets are hashed and attested by a workflow that has never run (REL1, REL6). The repository is public and its workflows name self-hosted runners; what keeps a fork's code off them is repository settings, not a file in the tree (`release.md` and `gate.md`, Unchecked). |
| L5 Control | Neither the agent nor the app reaches beyond what the user allowed (apps, the project folder, consequential actions, the one file a key is stored in), and the user can always stop it within 20 s. | Checked for Stop, Delete, project file access, provider keys and Undo (CNV7). Undo as built reaches beyond the thread it is pressed in: see CNV7 and Open owner decisions. Computer use: no L5 row is built (`computer-use.md`). |

An earlier draft had six. L3 One core is now part of L1, because the wrong build is the same one (a GUI deciding something itself is a view that disagrees with the source). L6 Secrets is now part of L5, because a key in a second file is the app reaching beyond what the user allowed. The ids L3 and L6 are retired, not reused. The gate (`gate.md`) is not a law: it is how the laws are enforced. `gate.nu` names three laws of its own (exact, ran, sound); they are laws about the gate, not about the product, and `gate.md` states them.

## Where the code is

None of the branches below is merged into `main`, and none is pushed. `spec/` itself lives only on branch `spec-first`. Each branch is a stack on the one before it; a row's check is cited as it stands at the tip of the last branch of its stack.

| Branch | Based on | What it holds | Rows |
| --- | --- | --- | --- |
| `eukhe-v0.10.88` | `main` | The pin moved from `eukhe-v0.10.73` to `eukhe-v0.10.88`; approvals removed with it. | Every row of this file but CNV6 and CNV7. Those older rows' checks exist on `main` as well, at the old pin. |
| `run-report` | `eukhe-v0.10.88` | Run report, Undo, turn diff. `smoke` gives its daemon a temp dir of its own. | CNV6, CNV7 |
| `cu-transcript` | `run-report` | Tool-result screenshots, `computer_smoke`. | CU2 |
| `eukhe-hash` | `eukhe-v0.10.88` | `eukhe.sha256`, the build-time check. | REL3 |
| `release` | `eukhe-hash` | `release.nu`, `assets.json`, `.github/workflows/release.yml`, and the flake output `launcher`: the Linux asset carries its own libraries. | REL1, REL6 and the release rows outside the laws |
| `gate` | `main` | `gate.nu`, `.githooks/`. | G1, G2, G6 |
| `gate-ci` | `gate` | `.github/workflows/gate.yml`, `gate.nu full --runner`, the `workflows` check, `check-pin` reading `eukhe.sha256` and its history, `computer_smoke` in the `smokes` check, smoke scratch dirs outside the OS temp dir. | G3, G5, G7 |

That is seven branches in three stacks: two on `eukhe-v0.10.88`, and `gate` → `gate-ci` on `main`. The gate rows are cited at the tip of `gate-ci` (`80a199acf`).

Two merged trees were built, both scratch and neither meant to land. `gate.md` (State) has the gate's runs on them in full.

| Tree | Holds | What it showed |
| --- | --- | --- |
| `integration` (`467c994bb`) | All seven branches as they stood before the two fixes named here. `release` conflicted in `AGENTS.md` only (two hunks, against `spec-first` and `gate-ci`, resolved by hand); everything else merged clean. | The gate rejected it: `nu gate.nu full --accept-skip macos` ended `REJECTED smokes selftest`. One cause: `smoke.rs:run_report` needs its outside step to be outside every Eukhe workspace root, Eukhe v0.10.88 counts the OS temp dir as a root, and the gate made its scratch dir there, so no run report came. Fixed on `run-report` (`79fde09cd`) and again on `gate-ci` (`80a199acf`). With three lines of that fix on a probe tree (deleted) `full` ended OK. Every other Linux check passed, and the seven core smokes, `computer_smoke`, `local_smoke` and the GTK `--smoke` and `--snapshot` passed by hand. The Linux release asset built there did not start on Debian 13 outside the dev shell (exit 127, `libpangocairo-1.0.so.0` not found); `release` has since changed the format (`release.md`). |
| `gate-ci-verify` (`09c7c2453`) | `gate-ci`, `cu-transcript` and `release` at `6cc5eb5b4`, with both fixes. Not `spec-first`, and not the last three commits of `release`. | `nu gate.nu selftest` with a login: 36 plants rejected by exactly their checks, 5 sound changes accepted, 1 not run (Swift). An earlier run on the same tree stopped at a smoke that failed a correct build (CNV6, Open owner decisions). |

No tree holds all seven at their present tips, so `full` has not run on what would land.

## Rows

A row is: an id, one sentence a user can check, its law, and the check a wrong implementation fails. A check is one of: a type that makes the wrong state not compile, a named clippy lint, a smoke function and its assertion, or a gate rule. A behavior change edits its row first. Every row in this file is enforced by a check that exists on the branch named above; PLANNED rows live only in the area files, which say so. "Exists" is not "ran": which checks have run, and where, is stated per area file and under Unchecked. An id is never reused: a gap in the numbering is a row that moved out or was retired. CNV4 (approval prompts) is retired: Eukhe removed approvals in v0.10.79, the pin bump removed them here, and CNV6 and CNV7 state what took their place.

Every smoke below drives the real core and the real Eukhe daemon. Every one except `local_smoke` also drives the real model; `local_smoke` (LOC1, LOC2) runs the bundled controller against stub engines and needs no login. Each row is derived from reading the assertion, and cites it.

Paths are relative to `core/examples/` unless they start with `linux/`, `macos/` or `core/src/`.

### Sidebar order

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| ORD1 | Within the Active list, threads are ordered by their last user message, newest first, and nothing else reorders them: not an answer that finishes later, a rename, opening or leaving a thread, or two restarts. Only a pin, a snooze, a settle and (when the Working section is on) a running turn take a thread out of the Active list. | L1 | `order_smoke.rs:Session::hold` watches every `Update::Threads` for 3 s after each of those events in `first_run`, `second_run` and `third_run` and fails on any other order. Fails a build that sorts by file write time or by last activity. The other lists' orders are under Unchecked. |
| ORD2 | A new user message moves its thread to the top, and it is still on top after a restart. | L1 | `order_smoke.rs:second_run` requires `["slow", "quick"]` after the send; `third_run` requires it after the restart. Fails a build that keeps creation order. |

### Working and stuck threads

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| RUN1 | While a turn runs, its thread shows Working the whole time with one start time: the elapsed counter never vanishes and never restarts, including across a tool step. | L1 | `working_smoke.rs:apply` records every busy→idle→busy flip, every busy update without `run_started_at` and every distinct start; `drive` fails on any flip or on more than one start. Fails a build that marks the thread idle between a tool step and the next model call, or stamps a new start for each step. |
| RUN2 | Stop takes a running thread out of Working within 20 s, and the daemon agrees the run ended. | L5 | `stuck_smoke.rs:drive` (`STOP_BOUND`) on a real `sleep 90` step, then `daemon_view` must report not streaming. Fails a build that only repaints the row. |
| RUN3 | After the session worker dies, the row agrees with the daemon's own view of the run within 45 s, and Stop still ends it within 20 s. | L1 | `stuck_smoke.rs:agree` after `kill_worker` (`SIGKILL`): three consecutive 1 s polls where the row's Working equals the daemon's streaming, inside `CRASH_BOUND`. Fails a build that trusts its last event. |
| RUN4 | Delete removes a thread within 20 s after Stop, after a worker death followed by Stop, or while it is still running. | L5 | `stuck_smoke.rs:delete` (`DELETE_BOUND`), called in `drive` for all three. Fails a build that leaves the row after Delete, or refuses to delete a thread whose run it cannot end. |

### Durability

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| DUR1 | Quitting the app mid-turn does not stop the turn: after 20 s closed, the reopened app shows the tool output and the reply, and the prompt appears once. | L2 | `durable_smoke.rs:drive`: `quit_mid_turn` fails unless the tool was still in flight, `daemon_alive` must connect after shutdown, the reopened view must satisfy `answered`, and exactly one `ItemKind::User` may exist. Fails a build that stops the daemon with the window or resends on reopen. |
| DUR2 | Everything the user set up survives a core restart: projects, a thread's title, pin and auto-settle choice, the archive, hidden models, settings, keybindings, project scripts and project overrides. | L2 | `smoke.rs:second_run` and `workspace_smoke.rs:second_run`, each on a second `Studio` over the same data dir. Fails a build that keeps any of these in memory only, or writes it where the next start does not read it. |
| DUR3 | Removing what was added leaves `models.json` and `auth.json` with exactly the providers they started with. | L2 | `providers_smoke.rs:cleanup` compares both files' provider sets with `Original`, and requires no `models.json` error. Fails a build that leaves a removed provider's entry or its key behind, or drops a provider the user had before. |

### Conversation

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| CNV1 | A turn's tool call really ran: the timeline shows its card, then the turn summary, then the reply, the file it wrote exists, and the summary lasts at least as long as each of its tools. | L1 | `smoke.rs:first_run`: `turn_done`, `file_holds` on both files, `check_summary_covers_tools`. Fails a build that shows a tool card for a call that did not run, puts the reply before the summary, or times a turn shorter than one of its tools. |
| CNV2 | A reopened thread shows exactly the transcript that streamed live, and a background thread's transcript has its whole turn. | L1 | `smoke.rs:first_run`: `shape(reopened) == shape(live)`; `Harness::transcript` fails an insert or update past the end or one that changes an item's id. On `run-report` the compared shape also holds which turn offers Undo, and a run report row if one is still in the live transcript at that point (CNV6 says why that is not known). Fails a build whose live fold and whose fold of the saved session differ in any item, turn or time. |
| CNV3 | A message sent while a turn runs lands after the prompt it follows and reaches the model; edit-from-here leaves only the new prompt. | L1 | `smoke.rs:round_four_settings` (`slow_at < steer_at`, the reply shows the steer), `smoke.rs:curate` (`texts == [REWIND]`). Fails a build that drops a message sent mid-run, shows it before the prompt it follows, or keeps the old prompts after edit-from-here. |
| CNV6 | Once a run that did something Undo cannot take back has ended, the timeline shows a run report naming exactly those steps, as the last row of that turn, after its reply; a turn that only changed files inside the project has no report. That the reopened thread still shows the row is not checked (Unchecked). | L1 | Branch `run-report`. `smoke.rs:run_report`: a real turn writes `undo.txt` in the project and `../outside/kept.txt` outside it (`smoke.rs:main` gives the daemon `TMPDIR=<scratch>/tmp`, because Eukhe counts the OS temp dir as a workspace root and a write under a root is no outside step); `ran.len() == 1 && ran[0].what.contains("kept.txt")` with `unknown` empty; `user < reply && reply < at && at == items.len() - 1` in the prompt's own turn; `report_at(&before).is_none()` for the turn before; the report must still be at the same index after the first Undo. Fails a build that reports no step, reports every bash step, or puts the report before the reply or under another turn. It does not fail a build that loses the report on reopen: `smoke.rs:first_run` requires `shape(reopened) == shape(live)`, but `live` is taken after `run_report`'s three Undos and the report was last asserted to be there after the first. Not "while it runs": in every run so far the row came from the core re-attaching at run end, and the `run_report` event arm in `core/src/transcript.rs` has never executed (Unchecked). |
| CNV7 | Undo and Diff are offered on one row only: the turn summary of the newest prompt, whether or not that turn has a run report. Diff shows every file that differs from the project as it was when the newest prompt not yet undone started. Undo asks first, then puts the whole project folder back to that moment. That is wider than the turn: it also takes back what the user changed by hand and what any other thread wrote in the project since then. It names the steps it cannot take back and leaves them done, answers "nothing to undo" once no prompt is left, and is refused while a run is going. | L5 | Branch `run-report`. `smoke.rs:run_report`: `offered` must be the one summary of the turn before, then the one summary of the new prompt's turn; after writing `mine.txt` by hand the diff must be exactly `mine.txt` and `undo.txt`; the first Undo must restore exactly those two paths, leave `smoke.txt`, `again.txt` and the outside `kept.txt`, and name the `kept.txt` step in `not_undone`; the second Undo must restore exactly `again.txt` (written by the second thread) and `smoke.txt`; the third must answer `NothingToUndo`. `smoke.rs:round_four_settings`: an Undo during a run answers `RunInProgress`. `linux/src/smoke.rs:undo`: a click on Undo in the real window, on a turn with no report, must show the confirmation while `smoke.txt` still exists, and only after the confirm must the file be gone and the result dialog name it. Fails a build that offers Undo on an older turn or only on a report, undoes without asking, undoes during a run, claims to take back the outside step, or restores a different set of files than Diff showed. It also fails a build whose Undo keeps the user's or another thread's files: the smoke pins the whole-project reach as built, so narrowing it is an Eukhe change that edits this row and those assertions together (Open owner decisions). |
| CNV5 | Usage shows the real tokens and cost of what ran, and its totals agree: read plus written is the total, and the per-day arrays sum to it. | L1 | `support/real_model.rs:check_usage` at the end of every core smoke; `workspace_smoke.rs:usage_consistent`. Fails a build that reports no entry, no tokens or no cost for the model that just ran, or whose totals and per-day arrays do not add up. |

### Providers

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| PRV1 | A provider the user adds, renames, narrows, refreshes or removes shows the same way in the model picker, and a thread on it gets a streamed reply: the signed-in built-in provider, a custom endpoint with its saved key, a fleet engine through the controller, and a thread opened before its model existed. | L1 | `providers_smoke.rs:built_in`, `add_and_chat`, `edit_and_keys`, `local_fleet`, `cleanup`, against the real model and the `provider_stub` process. Fails a build whose picker lists a model no thread can get a reply from, or keeps the old name or model list after an edit. |
| PRV2 | Pasting an endpoint's address finds its `/v1` API and lists its models; a closed port or a wrong key says which. | L1 | `providers_smoke.rs:discovery`. Fails a build that needs the `/v1` typed by hand, or reports a closed port and a wrong key with the same message. |
| PRV3 | A saved key is in `auth.json` and not in `models.json`, both files are 0600, no lock file is left, and no error message contains a key. | L5 | `providers_smoke.rs:check_files`; `Harness::failure` rejects any message containing `KEY` or `WRONG_KEY`. Fails a build that writes the key into `models.json`, leaves either file readable by others, leaves `auth.json.lock`, or quotes the key in an error. |

### Local page

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| LOC1 | An engine's state follows the engine and never vanishes: loaded while it answers (even at 4 s per request, for 45 s), "loaded, stale" and then unreachable once it stops answering, loaded again when it recovers. | L1 | `local_smoke.rs:drive`, on the bundled controller and two stub engines; every snapshot is checked, and both engines must pass through stale. Fails a build that keeps an engine "loaded" after it stops answering, drops a slow engine from the list, or never shows it loaded again. |
| LOC2 | When the local engine is gone the machine says no model is loaded and links to the other engine; a gone remote engine is unreachable with its error; a machine without a controller says why it has no telemetry. | L1 | `local_smoke.rs:drive` (`LocalMachineStatus::NoModel` with `elsewhere`, `Unreachable` with `error`, `note`). Fails a build that shows a machine whose engine is gone as unreachable, or an unreachable one with no reason. |
| LOC3 | The dashboard's live numbers are the engine's own `/metrics` and `nvidia-smi` values, with a 24 h series and today's tokens from history. | L1 | `workspace_smoke.rs:local_dashboard`, against a stub engine's `/metrics` and a fake `nvidia-smi` with known values. Fails a build that shows a number the engine or `nvidia-smi` did not report, or a series that is not 24 h long. |

### Workspace

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| WSP1 | The Files surface never reads outside the project and does not list its parent folder: reading through `..`, an absolute path or a symlink that escapes is refused as outside the project, and listing `..` fails. | L5 | `workspace_smoke.rs:files`: `read_file` of `../../../../etc/hosts`, `/etc/hosts` and the escaping link must each fail with "outside the project"; `list_directory` of `..` must fail, with any message. Fails a build that joins the path without checking where it resolves. What it leaves open is under Unchecked. |
| WSP2 | Git status, branches and diffs are the repository's own: branch, default branch, changed count, line numbers, ignored files left out, uncommitted work in the branch diff; and they update when the repository changes outside the app. | L1 | `workspace_smoke.rs:git_basics`, `diffs_and_worktree`, `terminal_and_commit` (the watcher step). Fails a build that counts ignored files, diffs against the wrong base, or shows the old status after a commit made outside the app. |
| WSP5 | A thread row carries its branch's pull request, a merged one settles the thread, and merging uses the repository's default method. | L1 | `workspace_smoke.rs:thread_links_and_forge`, against a fake `gh`. Fails a build that leaves a merged thread in the Active list, or merges with a method the repository did not choose. |

### Both GUIs

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| GUI1 | A core state a GUI does not handle cannot ship: every `Update` is routed by both GUIs. | L1 | Type: `Update` is matched with no wildcard arm in `linux/src/app.rs:apply_one` and no `default` in `macos/Sources/Features/Studio/StudioStore.swift:apply`; a new variant fails both builds. Fails a build that adds a core state and draws it in one GUI only. The Swift half has not been compiled since the branches above changed it: no Mac. |
| GUI2 | A fresh composer shows the daemon's default model, the thread then runs on the model and thinking level the composer showed, and a prompt typed in the real window produces the tool output, its file and the reply in the timeline. | L1 | `linux/src/smoke.rs:verify_turn`; `macos/Sources/App/Smoke.swift:checkComposer`, `checkUnset`. Fails a build whose composer shows one model or thinking level and starts the thread on another, or whose window shows a finished turn with no tool output or file. |

## Outside the laws

Checked today, but serving no law. The owner decides: name the law they serve, or accept them as plain regression smokes. They get no ids until then. The last four had ids (WSP3, WSP4, LOC4, GUI3) under laws they do not serve: L2 is about a GUI or the core dying and L5 about the agent's reach, and none of these is either.

| Behavior | Check |
| --- | --- |
| A terminal is a real PTY: echo, resize and reflow, colour, selection text, Ctrl+C, scrollback, exit on close. | `workspace_smoke.rs:terminal`, `reflow_and_scroll` |
| Project scripts import from `local-studio.json`, run in a terminal, and project overrides change settings for that project only; the setup script runs before the thread starts. | `workspace_smoke.rs:project_scripts_and_settings`, `worktree_setup` |
| Commit messages and pull request text come from the text model and follow the writing instructions and template. | `workspace_smoke.rs:text_generation_and_cleanup` |
| Thread search, pin order, archive, skills and commands lists, image attachments, fan-out threads. | `smoke.rs:round_two`, `curate`, `round_four_resources`, `round_four_sessions` |
| Syntax highlighting kinds and line state. | `smoke.rs:check_highlight` |
| The Python kernel is fetched on a launch without one and not fetched again. | `linux/src/smoke.rs:kernel`, `macos/Sources/App/KernelSmoke.swift:checkKernel` |
| A git action that cannot be done safely is refused with its reason, not attempted: push with no remote, a second publish, a diverged pull. | `workspace_smoke.rs:terminal_and_commit`, `forge` |
| Worktrees are only removed when safe: a cancelled setup removes its worktree and starts no thread, and the cleanup sweep removes an unchanged worktree but never one of an open thread. | `workspace_smoke.rs:worktree_setup`, `text_generation_and_cleanup` |
| The controller the app started stops when the app quits. | `workspace_smoke.rs:drive`: a connect to its port after `shutdown` must fail |
| A send the core rejects removes its bubble and puts the text back in the composer. | `linux/src/smoke.rs:follow_up`. Linux only |
| Composer keys (Ctrl+T, vim `dw`/`dd`/`u`), menus and shortcuts, copy as text, RTF and HTML, diff panel rendering. | `linux/src/smoke.rs:keys`, `macos/Sources/App/ShellSmoke.swift`, `macos/Sources/Features/Conversation/ConversationSmoke.swift:copyChecks`, `macos/Sources/Features/Panels/PanelSmoke.swift:verify` |

## Unchecked

Behavior a law needs and no check enforces. Listed so it is visible; none of it has a row.

- L2: the core or a GUI being killed (`SIGKILL`) mid-turn. `durable_smoke` only covers a clean `shutdown`.
- L2: a draft typed in the composer, or a queued message, surviving a quit.
- L2, L5: a known Eukhe issue, to be reported in the eukhe repo and not patched here: a session worker can outlive a daemon that was force-stopped. Seen at v0.10.88 in 2 of about 10 smoke runs on `integration`, after `workspace_smoke` and after `computer_smoke`: an `eukhe worker` process, reparented to the user's systemd, still alive 147 s later. Why is not known. For L5 it means a daemon that is gone does not show the agent stopped; for L2, what such a worker does to its session once a new daemon starts was not looked at. No smoke fails on it: RUN2 and RUN4 ask the daemon, not the process table. The gate's `smokes` check kills such a process and names it in a result that still passes (`gate.md` G5).
- L5: WSP1's listing half. For `list_directory` of `..` the smoke requires only that some failure came back, so a build that fails there for another reason passes; and listing through an absolute path or an escaping symlink is not tried at all.
- L1: CNV6's check fails a correct build when the model runs the outside write twice: the report then lists both steps, truthfully, and `ran.len() == 1` fails. Seen in one of two selftest runs on `gate-ci-verify`. The row is not weaker for it; the gate is less reliable (`gate.md` State).
- L1: the order inside the Snoozed list (wake time), the Settled list (settle time) and the Working section (run start), and that nothing but a pin, a snooze, a settle or a running turn takes a thread out of the Active list. `order_smoke` uses none of them; pin order alone is exercised, by `smoke.rs:round_two` (Outside the laws).
- L1: that the two GUIs draw the same state. GUI1 only proves neither ignores an `Update`; nothing stops a GUI from deciding something itself, and nothing runs the same scenario on both and compares.
- L1: two texts are written by hand in both GUIs and tied by no type or check: the Undo confirmation (`linux/src/flows.rs:confirm_undo` and the Swift `ShellConfirmation.undoPrompt`) and the turn diff's "not compared" and "no prompt yet" wording.
- L1: the run report while a run is still going. The `SessionEvent::RunReport` arm of `core/src/transcript.rs` has never executed in a smoke: the core re-attached at every run end and the event was discarded as already seen. It was checked by reading only.
- L1: a run report for a step that has no tool card (placed by time) and for a step Eukhe could not confirm (`unknown`). The smoke's one step matches its tool card.
- L1: a second, older view of a turn's changes remains in the core: the diff scopes "Latest turn" and "Turn N" are built from the file lists the core records, beside Eukhe's own snapshot diff ("Since last prompt"). Nothing compares the two.
- L5: Undo on a turn with no tool call, which has no summary row and so offers none; and Undo for an earlier editing turn once a chat-only prompt follows it (reported by the builder of `run-report`, not checked here). Eukhe's own undo could still reach both.
- L5: that CNV7's second Undo names `again.txt` depends on the second thread's write landing after the first thread's first prompt began. It held in all four recorded runs; the smoke does not force that order.
- L5: Undo, Diff and the run report on macOS. All Swift for them is unbuilt.
- L1: a wildcard arm would hide an unrouted `Update` from GUI1; `clippy::wildcard_enum_match_arm` is not enabled.
- L1: one known copy of core logic in a GUI: `macos/Sources/App/ProvidersSmoke.swift:refusal` repeats `core/src/scratch.rs:check_scratch_agent`.
- L1: macOS smokes cannot run without a Mac.
- L4: everything `release.md` lists under Unchecked: an `eukhe.sha256` written by hand in the commit that moves the pin, `EUKHE_BIN` at run time and in a development build, the binary a smoke is handed, and the repository settings that keep a fork's pull request off the self-hosted runners.
- L1: CNV6's reopen half. `smoke.rs:first_run` takes `live` after `run_report` has returned, which is after three Undos, and the report's presence is asserted only after the first (`report_at(...) == Some(at)`); nothing asserts it in `live` or in `reopened`. If the second or third Undo took the report out of the transcript, `shape(reopened) == shape(live)` would pass with no report on either side. The builder of `run-report` also recorded that the live row and the reopened row both come from the same rebuild (`core/src/transcript.rs:reset` and `ledger_reports`), so the equality compares that path with itself. Not planted or run for this file.
- L4: the Python kernel the app fetches at launch (`core/src/workspace/kernel.rs:kernel_install` runs `eukhe kernel install`). Verifying it is Eukhe's job, and Eukhe does it: uv, CPython and every package are checked against sha256 pins embedded in the `eukhe` binary (Eukhe `crates/eukhe-core/src/kernel/bootstrap/toolchain.rs:1-13`, `:31`, `:402-418` at the pinned tag). No hash for it is in this repo, so it is exactly as verified as the bundled `eukhe` is (REL3).
- L4: the controller's tailnet deploy downloads and installs a binary from another organisation's latest release with no hash (`controller/src/tailnet.ts:37-44`).
- L4: the controller's registry defaults to an unpinned `origin/main` (`controller/src/core.ts:59`).
- L5: Stop within 20 s is checked for a bash step only, not for a model that is streaming text or for a queued message.
- L5: keys in logs, in the transcript, in `Update::Notice`, or in the controller's data root.
- L1: the ACP path for other harnesses, which `AGENTS.md` describes and the code does not have yet.

## Open owner decisions

Listed, not decided.

- CNV7: whether Undo pressed in one thread may take back the user's own edits and other threads' files. Today it does, after a confirmation that says so. Narrowing it is an Eukhe change (its prompt snapshots are of the whole project), and L5 as worded ("the app does not reach beyond what the user allowed") reads either way until this is settled.
- CNV7: whether a turn with no tool call, and an editing turn followed by a chat-only prompt, should offer Undo.
- CNV6: which law the run report serves. It is under L1 here (the row is true or false by comparing it with Eukhe's own ledger); `computer-use.md` treats the report and Undo together as what replaced approvals, which would put it under L5.
- Whether the older "Latest turn" and "Turn N" diff scopes are removed, now that Eukhe's snapshot diff exists.
- Whether the texts both GUIs word by hand (Undo confirmation, turn diff states) move into the core.
- The rows under Outside the laws: name the law each serves, or accept them as plain regression smokes.
- The order in which the seven branches land. `release` refuses every tag until `gate.yml` (branch `gate-ci`) is on `main` and has run there on the owner's runners (`release.md` REL6). `gate-ci` reads `eukhe.sha256` only on a tree that has it, so its hash half does nothing until `eukhe-hash` lands beside it (`gate.md` G3). `gate-ci` on `main`'s pin fails its own smokes on a machine whose login a newer Eukhe wrote, so `eukhe-v0.10.88` lands before it or with it (`gate.md` State). `release` conflicts with `spec-first` and `gate-ci` in `AGENTS.md`, two hunks to merge by hand.
- The Eukhe issue under Unchecked (a session worker outliving a force-stopped daemon): report it to Eukhe; and whether a smoke here should fail on a leftover worker before Eukhe fixes it.
- WSP1: whether `workspace_smoke` should require the "outside the project" message for the parent listing too, and try a listing through an absolute path and a link. That is a code change on `eukhe-v0.10.88`; until then the row claims only what is asserted.
- CNV6: whether `smoke.rs:run_report` should accept a report that lists the outside step more than once (every line naming `kept.txt`), so a model that repeats the command does not fail a correct build. A code change on `run-report`.
- The Linux release asset as `release` now builds it: 506 MB, and `sudo` does not work in anything the app starts (`release.md`, Open owner decisions).
- The repository settings no file in the tree can enforce (`gate.md`, Open owner decisions): fork pull request workflows, the runner group, the ruleset on `main`, the `v*` tag ruleset and the `release` environment. The repository is public; until they are set, attaching a self-hosted runner to it lets a fork's pull request run code there.
- CNV6: whether `run-report` should assert the report in the reopened transcript (`report_at(reopened).is_some()` in `smoke.rs:first_run`, before or instead of relying on the equality). That is a code change on that branch; until it is made, the row claims only what is asserted.
