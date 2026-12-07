# Local Studio spec

What must be true of Local Studio, and the check that makes a wrong build fail.

## Laws

Proposed, for the owner to confirm. Each is one thing the owner wants to be true of the whole product; every row in `spec/` serves exactly one of them.

| Law | Statement | Status today |
| --- | --- | --- |
| L1 Truth | What the app shows about a session, a repository or an engine is what the Eukhe daemon, git or that engine itself reports, within a stated bound. The app never holds a view of its own that disagrees. | Checked for sessions, sidebar, git and the Local page (rows below). |
| L2 Durability | No user work is lost when a GUI or the core dies, quits or restarts: a running turn keeps running, nothing is replayed, and everything the user set up is still there. | Checked for a quit mid-turn and for restarts. A core crash (`SIGKILL`) is unchecked. |
| L3 One core | Both GUIs show the same state, because every decision is made once in `core/` and a GUI only draws `Update`s. | Checked only by types. No check compares the two GUIs. |
| L4 Provenance | Every byte the app downloads or executes is verified against a hash committed in this repo. | Not true today: see Unchecked and `release.md`. |
| L5 Control | Neither the agent nor the app reaches beyond what the user allowed (apps, the project folder, consequential actions), and the user can always stop it within 20 s. | Checked for Stop, Delete and project file access. Computer use: `computer-use.md`, all planned. |
| L6 Secrets | A key the user enters lives only in `auth.json` (mode 0600) and never appears in another file or in a message. | Checked for provider keys. Proposed by the spec author, not in the owner's list. |

L1 to L5 are the owner's candidates, with L1 widened from "the daemon" to "the daemon, git and the engines" because the same wrong build (a cached view the source never confirmed) breaks all three. The gate (`gate.md`) is not a law: it is how the laws are enforced.

## Rows

A row is: an id, one sentence a user can check, its law, and the check a wrong implementation fails. A check is one of: a type that makes the wrong state not compile, a named clippy lint, a smoke function and its assertion, or a gate rule. A behavior change edits its row first.

Every smoke below drives the real core, the real Eukhe daemon and the real model. None could be run where this file was written (no Eukhe login): each row is derived from reading the assertion, and cites it.

Paths are relative to `core/examples/` unless they start with `linux/`, `macos/` or `core/src/`.

### Sidebar order

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| ORD1 | Threads are listed by their last user message, newest first, and nothing else moves one: not an answer that finishes later, a rename, opening or leaving a thread, or two restarts. | L1 | `order_smoke.rs:Session::hold` watches every `Update::Threads` for 3 s after each of those events in `first_run`, `second_run` and `third_run` and fails on any other order. Fails a build that sorts by file write time or by last activity. |
| ORD2 | A new user message moves its thread to the top, and it is still on top after a restart. | L1 | `order_smoke.rs:second_run` requires `["slow", "quick"]` after the send; `third_run` requires it after the restart. Fails a build that keeps creation order. |

### Working and stuck threads

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| RUN1 | While a turn runs, its thread shows Working the whole time with one start time: the elapsed counter never vanishes and never restarts, including across a tool step. | L1 | `working_smoke.rs:apply` records every busy→idle→busy flip, every busy update without `run_started_at` and every distinct start; `drive` fails on any flip or on more than one start. |
| RUN2 | Stop takes a running thread out of Working within 20 s, and the daemon agrees the run ended. | L5 | `stuck_smoke.rs:drive` (`STOP_BOUND`) on a real `sleep 90` step, then `daemon_view` must report not streaming. Fails a build that only repaints the row. |
| RUN3 | After the session worker dies, the row agrees with the daemon's own view of the run within 45 s, and Stop still ends it within 20 s. | L1 | `stuck_smoke.rs:agree` after `kill_worker` (`SIGKILL`): three consecutive 1 s polls where the row's Working equals the daemon's streaming, inside `CRASH_BOUND`. Fails a build that trusts its last event. |
| RUN4 | Delete removes a thread within 20 s whether it was stopped, lost its worker, or is still running. | L5 | `stuck_smoke.rs:delete` (`DELETE_BOUND`), called in `drive` for all three. |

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
| PRV3 | A saved key is in `auth.json` only, both files are 0600, no lock file is left, and no error message contains a key. | L6 | `providers_smoke.rs:check_files`; `Harness::failure` rejects any message containing `KEY` or `WRONG_KEY`. |

### Local page

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| LOC1 | An engine's state follows the engine and never vanishes: loaded while it answers (even at 4 s per request, for 45 s), "loaded, stale" and then unreachable once it stops answering, loaded again when it recovers. | L1 | `local_smoke.rs:drive`, on the bundled controller and two stub engines; every snapshot is checked, and both engines must pass through stale. |
| LOC2 | When the local engine is gone the machine says no model is loaded and links to the other engine; a gone remote engine is unreachable with its error; a machine without a controller says why it has no telemetry. | L1 | `local_smoke.rs:drive` (`LocalMachineStatus::NoModel` with `elsewhere`, `Unreachable` with `error`, `note`). |
| LOC3 | The dashboard's live numbers are the engine's own `/metrics` and `nvidia-smi` values, with a 24 h series and today's tokens from history. | L1 | `workspace_smoke.rs:local_dashboard`. |
| LOC4 | The controller the app started stops when the app quits. | L5 | `workspace_smoke.rs:drive`: a connect to its port after `shutdown` must fail. |

### Workspace

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| WSP1 | The Files surface never reads or lists outside the project: `..`, an absolute path, a symlink that escapes and the parent folder are all refused. | L5 | `workspace_smoke.rs:files` (each must fail with "outside the project"). |
| WSP2 | Git status, branches and diffs are the repository's own: branch, default branch, changed count, line numbers, ignored files left out, uncommitted work in the branch diff; and they update when the repository changes outside the app. | L1 | `workspace_smoke.rs:git_basics`, `diffs_and_worktree`, `terminal_and_commit` (the watcher step). |
| WSP3 | A git action that cannot be done safely is refused with its reason, not attempted: push with no remote, a second publish, a diverged pull. | L2 | `workspace_smoke.rs:terminal_and_commit`, `forge`. |
| WSP4 | Worktrees are only removed when safe: a cancelled setup removes its worktree and starts no thread, and the cleanup sweep removes an unchanged worktree but never one of an open thread. | L2 | `workspace_smoke.rs:worktree_setup`, `text_generation_and_cleanup`. |
| WSP5 | A thread row carries its branch's pull request, a merged one settles the thread, and merging uses the repository's default method. | L1 | `workspace_smoke.rs:thread_links_and_forge`, against a fake `gh`. |

### Both GUIs

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| GUI1 | A core state a GUI does not handle cannot ship: every `Update` is routed by both GUIs. | L3 | Type: `Update` is matched with no wildcard arm in `linux/src/app.rs:apply_one` and no `default` in `macos/Sources/Features/Studio/StudioStore.swift:apply`; a new variant fails both builds. |
| GUI2 | A fresh composer shows the daemon's default model, the thread then runs on the model and thinking level the composer showed, and a prompt typed in the real window produces the tool output, its file and the reply in the timeline. | L1 | `linux/src/smoke.rs:verify_turn`; `macos/Sources/App/Smoke.swift:checkComposer`, `checkUnset`. |
| GUI3 | A send the core rejects removes its bubble and puts the text back in the composer. | L2 | `linux/src/smoke.rs:follow_up`. Linux only. |

## Outside the laws

Checked today, but serving no proposed law. The owner decides: name the law they serve, or accept them as plain regression smokes. They get no ids until then.

| Behavior | Check |
| --- | --- |
| A terminal is a real PTY: echo, resize and reflow, colour, selection text, Ctrl+C, scrollback, exit on close. | `workspace_smoke.rs:terminal`, `reflow_and_scroll` |
| Project scripts import from `local-studio.json`, run in a terminal, and project overrides change settings for that project only; the setup script runs before the thread starts. | `workspace_smoke.rs:project_scripts_and_settings`, `worktree_setup` |
| Commit messages and pull request text come from the text model and follow the writing instructions and template. | `workspace_smoke.rs:text_generation_and_cleanup` |
| Thread search, pin order, archive, skills and commands lists, image attachments, fan-out threads. | `smoke.rs:round_two`, `curate`, `round_four_resources`, `round_four_sessions` |
| Syntax highlighting kinds and line state. | `smoke.rs:check_highlight` |
| The Python kernel is fetched on a launch without one and not fetched again. | `linux/src/smoke.rs:kernel`, `macos/Sources/App/KernelSmoke.swift:checkKernel` |
| Composer keys (Ctrl+T, vim `dw`/`dd`/`u`), menus and shortcuts, copy as text, RTF and HTML, diff panel rendering. | `linux/src/smoke.rs:keys`, `macos/Sources/App/ShellSmoke.swift`, `macos/Sources/Features/Conversation/ConversationSmoke.swift:copyChecks`, `macos/Sources/Features/Panels/PanelSmoke.swift:verify` |

## Unchecked

Behavior a law needs and no check enforces. Listed so it is visible; none of it has a row.

- L2: the core or a GUI being killed (`SIGKILL`) mid-turn. `durable_smoke` only covers a clean `shutdown`.
- L2: a draft typed in the composer, or a queued message, surviving a quit.
- L3: that the two GUIs draw the same state. GUI1 only proves neither ignores an `Update`; nothing stops a GUI from deciding something itself, and nothing runs the same scenario on both and compares.
- L3: a wildcard arm would hide an unrouted `Update` from GUI1; `clippy::wildcard_enum_match_arm` is not enabled.
- L3: one known copy of core logic in a GUI: `macos/Sources/App/ProvidersSmoke.swift:refusal` repeats `core/src/scratch.rs:check_scratch_agent`.
- L3: macOS smokes cannot run without a Mac; GUI3 has no macOS counterpart.
- L4: the bundled `eukhe` is checked only against the `SHA256SUMS` of the same release it came from (`eukhe.nu:fetch`), a cached binary is not re-hashed, and `EUKHE_BIN` skips the check. No hash is committed.
- L4: the controller's tailnet deploy downloads and installs a binary from another organisation's latest release with no hash (`controller/src/tailnet.ts:37-44`).
- L4: the controller's registry defaults to an unpinned `origin/main` (`controller/src/core.ts:59`).
- L5: Stop within 20 s is checked for a bash step only, not for a model that is streaming text or for a queued message.
- L6: keys in logs, in the transcript, in `Update::Notice`, or in the controller's data root.
- L1: the ACP path for other harnesses, which `AGENTS.md` describes and the code does not have yet.
