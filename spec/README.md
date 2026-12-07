# Local Studio spec

What must be true of Local Studio, and the check that makes a wrong build fail.

## Laws

All four are proposals by the spec author, for the owner to confirm, change or replace. None is the owner's own wording. Each is one thing meant to be true of the whole product. Every requirement row serves exactly one of them; the gate rows in `gate.md` enforce rows and serve no law of their own.

| Law | Statement | Status today |
| --- | --- | --- |
| L1 Truth | What the app shows about a session, a repository or an engine is what the Eukhe daemon, git or that engine itself reports, within a stated bound. Neither the core nor a GUI holds a view of its own that disagrees, so both GUIs show the same state: every decision is made once in `core/` and a GUI only draws `Update`s. | Checked for sessions, the Active list, git and the Local page (rows below). That the two GUIs agree is checked only by types. |
| L2 Durability | No user work is lost when a GUI or the core dies, quits or restarts: a running turn keeps running, nothing is replayed, and everything the user set up is still there. | Checked for a quit mid-turn and for restarts. A core crash (`SIGKILL`) is unchecked. |
| L4 Provenance | Every byte the app downloads or executes is verified against a hash committed in this repo. | Not true today, and no row enforces it: the rows are PLANNED in `release.md`; see Unchecked. |
| L5 Control | Neither the agent nor the app reaches beyond what the user allowed (apps, the project folder, consequential actions, the one file a key is stored in), and the user can always stop it within 20 s. | Checked for Stop, Delete, project file access and provider keys. Computer use: `computer-use.md`, all PLANNED. |

An earlier draft had six. L3 One core is now part of L1, because the wrong build is the same one (a GUI deciding something itself is a view that disagrees with the source). L6 Secrets is now part of L5, because a key in a second file is the app reaching beyond what the user allowed. The ids L3 and L6 are retired, not reused. The gate (`gate.md`) is not a law: it is how the laws are enforced.

## Rows

A row is: an id, one sentence a user can check, its law, and the check a wrong implementation fails. A check is one of: a type that makes the wrong state not compile, a named clippy lint, a smoke function and its assertion, or a gate rule. A behavior change edits its row first. Every row in this file is enforced by a check that exists; PLANNED rows live only in the area files, which say so. An id is never reused: a gap in the numbering is a row that moved out.

Every smoke below drives the real core and the real Eukhe daemon. Every one except `local_smoke` also drives the real model; `local_smoke` (LOC1, LOC2) runs the bundled controller against stub engines and needs no login. None was run where this file was written: the real-model smokes for lack of an Eukhe login, `local_smoke` for lack of disk (its build and the `eukhe` download did not fit the machine's 2.5 GB `/tmp`). Each row is derived from reading the assertion, and cites it.

Paths are relative to `core/examples/` unless they start with `linux/`, `macos/` or `core/src/`.

### Sidebar order

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| ORD1 | Within the Active list, threads are ordered by their last user message, newest first, and nothing else reorders them: not an answer that finishes later, a rename, opening or leaving a thread, or two restarts. Only a pin, a snooze, a settle and (when the Working section is on) a running turn take a thread out of the Active list. | L1 | `order_smoke.rs:Session::hold` watches every `Update::Threads` for 3 s after each of those events in `first_run`, `second_run` and `third_run` and fails on any other order. Fails a build that sorts by file write time or by last activity. The other lists' orders are under Unchecked. |
| ORD2 | A new user message moves its thread to the top, and it is still on top after a restart. | L1 | `order_smoke.rs:second_run` requires `["slow", "quick"]` after the send; `third_run` requires it after the restart. Fails a build that keeps creation order. |

### Working and stuck threads

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| RUN1 | While a turn runs, its thread shows Working the whole time with one start time: the elapsed counter never vanishes and never restarts, including across a tool step. | L1 | `working_smoke.rs:apply` records every busy→idle→busy flip, every busy update without `run_started_at` and every distinct start; `drive` fails on any flip or on more than one start. |
| RUN2 | Stop takes a running thread out of Working within 20 s, and the daemon agrees the run ended. | L5 | `stuck_smoke.rs:drive` (`STOP_BOUND`) on a real `sleep 90` step, then `daemon_view` must report not streaming. Fails a build that only repaints the row. |
| RUN3 | After the session worker dies, the row agrees with the daemon's own view of the run within 45 s, and Stop still ends it within 20 s. | L1 | `stuck_smoke.rs:agree` after `kill_worker` (`SIGKILL`): three consecutive 1 s polls where the row's Working equals the daemon's streaming, inside `CRASH_BOUND`. Fails a build that trusts its last event. |
| RUN4 | Delete removes a thread within 20 s after Stop, after a worker death followed by Stop, or while it is still running. | L5 | `stuck_smoke.rs:delete` (`DELETE_BOUND`), called in `drive` for all three. |

### Durability

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| DUR1 | Quitting the app mid-turn does not stop the turn: after 20 s closed, the reopened app shows the tool output and the reply, and the prompt appears once. | L2 | `durable_smoke.rs:drive`: `quit_mid_turn` fails unless the tool was still in flight, `daemon_alive` must connect after shutdown, the reopened view must satisfy `answered`, and exactly one `ItemKind::User` may exist. Fails a build that stops the daemon with the window or resends on reopen. |
| DUR2 | Everything the user set up survives a core restart: projects, a thread's title, pin and auto-settle choice, the archive, hidden models, settings, keybindings, project scripts and project overrides. | L2 | `smoke.rs:second_run` and `workspace_smoke.rs:second_run`, each on a second `Studio` over the same data dir. |
| DUR3 | Removing what was added leaves `models.json` and `auth.json` with exactly the providers they started with. | L2 | `providers_smoke.rs:cleanup` compares both files' provider sets with `Original`, and requires no `models.json` error. |

### Conversation

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| CNV1 | A turn's tool call really ran: the timeline shows its card, then the turn summary, then the reply, the file it wrote exists, and the summary lasts at least as long as each of its tools. | L1 | `smoke.rs:first_run`: `turn_done`, `file_holds` on both files, `check_summary_covers_tools`. |
| CNV2 | A reopened thread shows exactly the transcript that streamed live, and a background thread's transcript has its whole turn. | L1 | `smoke.rs:first_run`: `shape(reopened) == shape(live)`; `Harness::transcript` fails an insert or update past the end or one that changes an item's id. |
| CNV3 | A message sent while a turn runs lands after the prompt it follows and reaches the model; edit-from-here leaves only the new prompt. | L1 | `smoke.rs:round_four_settings` (`slow_at < steer_at`, the reply shows the steer), `smoke.rs:curate` (`texts == [REWIND]`). |
| CNV4 | A supervised thread asks before its first write, a full-access thread never asks, and "always allow this session" asks once for two writes. | L5 | `smoke.rs:first_run` (`asked >= 1`, none for the second thread), `smoke.rs:round_four`. Eukhe removed approvals in v0.10.79: the pin bump replaces this row with the run report and undo before it changes code. |
| CNV5 | Usage shows the real tokens and cost of what ran, and its totals agree: read plus written is the total, and the per-day arrays sum to it. | L1 | `support/real_model.rs:check_usage` at the end of every core smoke; `workspace_smoke.rs:usage_consistent`. |

### Providers

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| PRV1 | A provider the user adds, renames, narrows, refreshes or removes shows the same way in the model picker, and a thread on it gets a streamed reply: the signed-in built-in provider, a custom endpoint with its saved key, a fleet engine through the controller, and a thread opened before its model existed. | L1 | `providers_smoke.rs:built_in`, `add_and_chat`, `edit_and_keys`, `local_fleet`, `cleanup`, against the real model and the `provider_stub` process. |
| PRV2 | Pasting an endpoint's address finds its `/v1` API and lists its models; a closed port or a wrong key says which. | L1 | `providers_smoke.rs:discovery`. |
| PRV3 | A saved key is in `auth.json` and not in `models.json`, both files are 0600, no lock file is left, and no error message contains a key. | L5 | `providers_smoke.rs:check_files`; `Harness::failure` rejects any message containing `KEY` or `WRONG_KEY`. |

### Local page

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| LOC1 | An engine's state follows the engine and never vanishes: loaded while it answers (even at 4 s per request, for 45 s), "loaded, stale" and then unreachable once it stops answering, loaded again when it recovers. | L1 | `local_smoke.rs:drive`, on the bundled controller and two stub engines; every snapshot is checked, and both engines must pass through stale. |
| LOC2 | When the local engine is gone the machine says no model is loaded and links to the other engine; a gone remote engine is unreachable with its error; a machine without a controller says why it has no telemetry. | L1 | `local_smoke.rs:drive` (`LocalMachineStatus::NoModel` with `elsewhere`, `Unreachable` with `error`, `note`). |
| LOC3 | The dashboard's live numbers are the engine's own `/metrics` and `nvidia-smi` values, with a 24 h series and today's tokens from history. | L1 | `workspace_smoke.rs:local_dashboard`. |

### Workspace

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| WSP1 | The Files surface never reads or lists outside the project: `..`, an absolute path, a symlink that escapes and the parent folder are all refused. | L5 | `workspace_smoke.rs:files` (each must fail with "outside the project"). |
| WSP2 | Git status, branches and diffs are the repository's own: branch, default branch, changed count, line numbers, ignored files left out, uncommitted work in the branch diff; and they update when the repository changes outside the app. | L1 | `workspace_smoke.rs:git_basics`, `diffs_and_worktree`, `terminal_and_commit` (the watcher step). |
| WSP5 | A thread row carries its branch's pull request, a merged one settles the thread, and merging uses the repository's default method. | L1 | `workspace_smoke.rs:thread_links_and_forge`, against a fake `gh`. |

### Both GUIs

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| GUI1 | A core state a GUI does not handle cannot ship: every `Update` is routed by both GUIs. | L1 | Type: `Update` is matched with no wildcard arm in `linux/src/app.rs:apply_one` and no `default` in `macos/Sources/Features/Studio/StudioStore.swift:apply`; a new variant fails both builds. |
| GUI2 | A fresh composer shows the daemon's default model, the thread then runs on the model and thinking level the composer showed, and a prompt typed in the real window produces the tool output, its file and the reply in the timeline. | L1 | `linux/src/smoke.rs:verify_turn`; `macos/Sources/App/Smoke.swift:checkComposer`, `checkUnset`. |

## Outside the laws

Checked today, but serving no proposed law. The owner decides: name the law they serve, or accept them as plain regression smokes. They get no ids until then. The last four had ids (WSP3, WSP4, LOC4, GUI3) under laws they do not serve: L2 is about a GUI or the core dying and L5 about the agent's reach, and none of these is either.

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
- L1: the order inside the Snoozed list (wake time), the Settled list (settle time) and the Working section (run start), and that nothing but a pin, a snooze, a settle or a running turn takes a thread out of the Active list. `order_smoke` uses none of them; pin order alone is exercised, by `smoke.rs:round_two` (Outside the laws).
- L1: that the two GUIs draw the same state. GUI1 only proves neither ignores an `Update`; nothing stops a GUI from deciding something itself, and nothing runs the same scenario on both and compares.
- L1: a wildcard arm would hide an unrouted `Update` from GUI1; `clippy::wildcard_enum_match_arm` is not enabled.
- L1: one known copy of core logic in a GUI: `macos/Sources/App/ProvidersSmoke.swift:refusal` repeats `core/src/scratch.rs:check_scratch_agent`.
- L1: macOS smokes cannot run without a Mac.
- L4: the bundled `eukhe` is checked only against the `SHA256SUMS` of the same release it came from (`eukhe.nu:fetch`), a cached binary is not re-hashed, and `EUKHE_BIN` skips the check. No hash is committed.
- L4: the Python kernel the app fetches at launch (`core/src/workspace/kernel.rs:kernel_install` runs `eukhe kernel install`). Verifying it is Eukhe's job, and Eukhe does it: uv, CPython and every package are checked against sha256 pins embedded in the `eukhe` binary (Eukhe `crates/eukhe-core/src/kernel/bootstrap/toolchain.rs:1-13`, `:31`, `:402-418` at the pinned tag). No hash for it is in this repo, so it is exactly as verified as the bundled `eukhe` is, which is the line above.
- L4: the controller's tailnet deploy downloads and installs a binary from another organisation's latest release with no hash (`controller/src/tailnet.ts:37-44`).
- L4: the controller's registry defaults to an unpinned `origin/main` (`controller/src/core.ts:59`).
- L5: Stop within 20 s is checked for a bash step only, not for a model that is streaming text or for a queued message.
- L5: keys in logs, in the transcript, in `Update::Notice`, or in the controller's data root.
- L1: the ACP path for other harnesses, which `AGENTS.md` describes and the code does not have yet.
