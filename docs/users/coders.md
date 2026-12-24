# Local Studio for coders

This page is for software developers who use Local Studio to work on code with an agent.
It covers projects, threads, models and harnesses, the run report, Undo and Diff, git,
terminals, autocomplete, search, local models, computer use, and the new browser use, Skill
Distill and Inference Optimizer features. When something does not work, see
[Troubleshooting](troubleshooting.md); for short how-tos, see [Recipes](recipes.md).

Shortcuts are written the macOS way. On Linux, `Cmd` is `Ctrl` and `Option` is `Alt`.
Every default shortcut can be changed in Settings > Keybindings on both platforms. The
defaults live in `core/src/workspace/settings.rs:DEFAULT_KEYBINDINGS`.

Platform marks: **Linux** means the GTK app (`linux/`), **macOS** means the SwiftUI app
(`macos/`). When a feature exists on only one, or was not verified on one, this page says so.

## 1. How it works

- The agent engine is Eukhe. It runs as a daemon (`eukhe --mode daemon`) outside the
  window. Local Studio is a client of it.
- A thread is an Eukhe session. It keeps running after you close the window, and the
  Eukhe TUI sees the same sessions (spec DUR1).
- Tools, skills, sessions, memory and inference are Eukhe's. Local Studio shows them and
  adds projects, git, terminals, search, usage and the local model fleet.
- The agent is **not sandboxed**. It runs commands as you. Your safety tools are: watching
  the timeline, Stop, the run report, Diff and Undo.

## 2. Projects

A project is a folder on disk, usually a git repository.

- Add one:
  - **Linux**: the folder+ button at the top of the sidebar: *Add Folder* or *Clone
    Repository*.
  - **macOS**: *File > Add Project* or *File > Clone Repository*.
- Project settings:
  - **Linux**: project menu > *Project Settings*, pages *Defaults* and *Scripts*. You can
    import a `local-studio.json` file there.
  - **macOS**: Settings > Project.
- Scripts: project scripts run from the scripts menu in the thread header. Worktree-setup
  scripts run when a thread gets a new worktree (for example `npm install` or copying an
  `.env` file).
- Remove a project from its project menu. This removes it from Local Studio, not from disk.

## 3. Threads

All threads of all projects share one sidebar. It is ordered by the last message *you*
sent, not by later agent activity (spec ORD1, ORD2).

Shelves: Active, Pinned, Snoozed, Settled, Archive, and an optional Working section
(Settings > General > Organization).

Thread actions:

- **Linux**: right-click the row: Pin, Settle, Snooze, Move Up / Down (pinned threads),
  Auto-settle, Rename, Regenerate Title, Mark Unread, Fork Thread, New Thread on `<branch>`,
  Restart Agent Session, Filter by project, Copy (Thread ID, Path, Branch), Project
  Settings, Archive, Delete.
- **macOS**: right-click the row in the sidebar for the full list: New Thread on
  `<branch>`, Pin, Settle, Snooze, Rename, Regenerate Title, Restart Agent Session, Mark
  Unread, Filter by project, Auto-settle, Copy (Path, Branch, Thread ID), Project Settings,
  Archive, Delete. The Thread menu in the menu bar has a shorter list. macOS has no Fork
  and no Move Up / Down.
- On both, Cmd-click or Shift-click rows to mark several, then act on all of them: on
  Linux from the bar that appears in the sidebar, on macOS from the right-click menu.

Useful keys:

| Action | Key |
| --- | --- |
| New thread | `Cmd+N` |
| New local thread | `Cmd+Shift+N` |
| New thread without a project | `Cmd+Option+N` |
| Jump to thread 1..9 (hold the modifier to see hints) | `Cmd+1`..`Cmd+9` |
| Recent threads | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Previous / next thread | `Cmd+Shift+[` / `Cmd+Shift+]` |
| Pin / Settle | `Cmd+Shift+P` / `Cmd+Shift+S` |
| Copy thread reference | `Cmd+Shift+C` |
| Close thread | `Cmd+W` |

Stop ends a run, and Delete removes a thread, within 20 s, even a stuck one (RUN2 to RUN4).
If the daemon is a different version from the app, a banner offers *Restart Daemon*.

## 4. The composer

- **Model**: `Cmd+Shift+M` opens the picker. It has favorites and hidden models.
  `Cmd+Shift+Up` / `Down` jumps between providers; `Cmd+1`..`9` picks while it is open.
- **Thinking / effort**: `Cmd+Shift+E`.
- **Workspace**: `Cmd+Shift+X` switches between Local (work in the project folder) and
  Worktree (a git worktree of its own). Set the default in Settings > General.
  `Cmd+Shift+L` picks a previous worktree.
- **Branch**: `Cmd+Shift+G`.
- **Compare models (fan out)**: send one prompt to several models, one thread each.
  On Linux this is *Compare Models (fan out)* in the composer options; on macOS it is
  *Run on several models* in the model picker (Cmd-click to add models).
- **Attach**: files and images, on both platforms (the paperclip button, paste or drop).
  `@` mentions a file in the project.
- **Slash menu**: `/model`, `/guide`, Eukhe's session commands (`/compact`, `/refine`,
  `/auto`, `/remind`, `/force`, `/dynamic-workflow`), prompt templates, and
  `/skill:<name>`. Skills are listed with their source: App, Repo, Project, Personal or
  System (`core/src/skills.rs`).
- **Stash** the prompt: `Cmd+S`.
- **While a run is going**, a new message is queued or steers the run (a setting).
  `Cmd+Shift+Return` sends a queued message now.
- The context meter shows how full the model's window is (both platforms; a setting turns
  it off).
- **Vim mode**: Settings > General > Keyboard (Linux: `linux/src/vim.rs`).

### Worktrees for parallel work

Use Worktree mode to let several threads change the same repository at once without
stepping on each other. Each gets its own checkout and branch. Cleanup rules for old
worktrees are in Settings > Storage. *New Thread on `<branch>`* starts a thread on an
existing branch.

Each worktree also has its own [jj](https://jj-vcs.dev) history, in its `.jj` folder. The app
records the files there before each prompt and after each run, also the ones nobody committed.
You and the agent keep using git as usual; with the `jj` tool installed, these work in the
worktree too:

- `jj op log` lists the recorded states, and `jj op restore <id>` goes back to one: files,
  uncommitted work and the branch, even after a `git reset --hard`. The branch moves the next
  time the app reads the worktree.
- `jj undo` takes back the last step.
- `jj commit -m "..."` commits to the branch. A jj commit without a description stays uncommitted
  work.

An agent can also open more checkouts of a worktree with `eukhe workspace`. They share its history,
and what they merge back arrives as uncommitted work.

None of this can reach your project folder or another thread. What it does not keep: files git
ignores, new files over 1 MB, and the history itself once the worktree is cleaned up. A
repository jj cannot read exactly as git does (Git LFS, a sparse checkout, a partial clone)
gets a plain git worktree without a history. A `.jj` folder you made yourself is left alone.

## 5. Harnesses: Eukhe, Claude Code, Codex

Today every thread runs on Eukhe. Eukhe can call many providers (Anthropic, OpenAI, local
endpoints, and others).

**Not built yet**: running Claude Code or Codex as the harness of a thread. The planned
design connects them over the Agent Client Protocol (ACP), through their ACP adapters
(`claude-agent-acp`, `codex-acp`). Until that lands, run those tools in a terminal tab if
you want them next to a thread.

## 6. Run report, Diff and Undo

These are Eukhe's features, shown in the timeline (spec CNV6, CNV7).

- **Turn summary**: the newest prompt's summary row offers *Diff* and *Undo*. Older turns
  do not.
- **Diff** shows everything in the project that changed since that prompt started.
  That includes your own edits and other threads' edits in the same folder.
- **Undo** asks first. Then it puts the **whole project** back to how it was at the start
  of the newest prompt not yet undone. It also takes back your manual edits and other
  threads' changes made since. Press Undo again to go one prompt further back.
  In a worktree, a pull made since then that is not committed yet is taken back too. Undo
  moves no commits: after a finished pull or a commit, the files are older than the branch,
  and committing them would take that work out of it.
  `Cmd+Z` triggers it when no text field or terminal has focus. Undo is refused while a
  run is going.
- **Run report**: if the run did something outside the project (for example wrote a file
  in another folder), the turn ends with a run report row listing those steps. Undo cannot
  take them back and names them as not undone. A run that only touched the project has no
  report.

Tip: use a worktree thread when you want Undo to affect only that thread's work.

## 7. Right panel and files

Toggle with `Cmd+Option+B`; switch tabs with `Ctrl+Cmd+Left` / `Right` (Linux:
`Ctrl+Super+Left` / `Right`).

- **Diff** (`Cmd+D`): stacked or split layout, hide whitespace.
- **Files**: read-only, confined to the project (WSP1).
- **Browser**: a manual preview, good for `localhost` dev servers. `Cmd+Shift+J` opens it,
  `Cmd+R` reloads, `Cmd+L` focuses the address, `Cmd+=` / `Cmd+-` / `Cmd+0` zoom.
  Linux uses WebKitGTK, macOS WKWebView. The agent cannot drive this browser; browser use
  (section 19) gives it a separate, headless one.
- **Terminal**, **Pull requests**, **Agents** (subagents, with *Cancel Subagent*).
- **Device**: iOS simulators (through `xcrun simctl`, macOS) and Android emulators and
  devices (through `adb`).

Search the project:

- **Go to file**: `Cmd+P`.
- **Search project contents**: `Cmd+Shift+F`.
- **Open in editor**: `Cmd+O` opens your favorite editor.

## 8. Terminals

Terminals are real PTYs, emulated by libghostty-vt in the core.

| Action | Key |
| --- | --- |
| Toggle the bottom terminal drawer | `Cmd+J` |
| Split / split vertically (terminal focused) | `Cmd+D` / `Cmd+Shift+D` |
| New terminal (terminal focused) | `Cmd+N` |
| Close terminal (terminal focused) | `Cmd+W` |

On Linux a focused terminal also takes `Ctrl+Shift+T` (new), `D` (split side by side),
`E` (split stacked), `W` (close), `C` (copy), `V` (paste) and `A` (add to chat). The
context menu has *Add to Chat* (send output to the composer), *Copy*, *Paste* and *Copy
Recent Output*. Font, scrollback and cursor blink are in Settings.

Shortcuts that would clash with a shell (`Cmd+K`, `Cmd+P`, `Cmd+L`, `Cmd+[`) are off while
a terminal has focus.

## 9. Git and pull requests

- The thread header has one git button whose main action fits the state: *Commit*,
  *Pull*, *Push*, *Publish*, *Create PR* or *View PR*.
- *Pull* in your project folder only moves the branch forward, and refuses when you have commits
  of your own. In a thread's worktree it merges, over uncommitted work too. When both sides
  changed the same lines, the conflicts are marked in the files: resolve them, or ask the agent
  to, then *Commit*. On macOS the button reads *Sync* (pull, then push) when you also have
  commits to push.
- Commit messages and PR text are written by a text model. Set its writing style,
  instructions and PR templates in Settings > Source Control. Merge method, background
  fetch and auto-pull are there too.
- The thread row shows a link to its PR. When the PR is merged, the thread settles (WSP5).
- You can check out a PR, and browse them on the Pull Requests page (Linux: sidebar footer
  button; macOS: *View > Pull Requests*). `Cmd+Shift+K` copies the PR number.

## 10. Autocomplete

The composer shows ghost text learned only from prompts you sent (spec AC1 to AC3).

- `Tab` accepts. Typing past a suggestion refuses that word, and the refusal is saved.
- It never learns slash commands, inline code, code-shaped tokens, pastes over 40 lines or
  4000 characters, or anything sent while the setting is off.
- The model is `autocomplete.json` in the Local Studio data dir. If the file is broken it
  starts over; if it is from a newer version, autocomplete turns off and leaves it alone.
- Toggle: Settings > General > Autocomplete.
- The ghost text is verified in the **Linux** composer. The **macOS** composer has it too,
  but that code has not been built or checked on a Mac yet.

## 11. Thread search

The sidebar search field (Linux: `Ctrl+F`, or *Search threads* in the palette; macOS:
*View > Focus > Search Threads*) matches thread titles, project names and message text. It finds
text inside words and with typos (about one per four letters), ranks the best matches
first, and answers in under 16 ms at 5000 threads (SRCH1 to SRCH3). Renames, deletes and
new messages show up in the next answer.

## 12. Command palette and keyboard-only flow

- `Cmd+K`: command palette.
- `F6` / `Shift+F6`, or `Cmd+Option+Right` / `Left`: move focus between sidebar,
  timeline, composer, panel and terminal.
- `Cmd+L`: focus the composer. `Cmd+[` / `Cmd+]`: back / forward. `Cmd+B`: toggle the
  sidebar.
- `Cmd+C` with a timeline message focused copies it exactly.
- `Cmd+,`: Settings. `Cmd+U`: Usage.

## 13. Usage

`Cmd+U` opens Usage: views Cost / Tokens / Limits (keys `c` / `t` / `l`), periods
24h / 7d / 30d / 90d (`Cmd+Shift+1`..`4`). Numbers come from Eukhe's sessions, with real
tokens and cost (CNV5).

## 14. Providers and local models

- Settings > Providers: API keys for built-in providers (kept in Eukhe's `auth.json`,
  mode 0600), and custom endpoints (OpenAI-compatible, OpenAI Responses, Anthropic) with
  `/v1` discovery and *Test Connection*. Subscription sign-in happens in the Eukhe TUI with
  `/login`.
- Settings > Local: the local controller (port 18091), fleet key, machines, tailnet
  deploy and connect, registry download and share. The Local page shows each machine's
  decode speed, first-token time, requests in flight, KV cache, GPUs, memory and power, and
  each engine as loaded, stale, unreachable or no model loaded (LOC1 to LOC3). See
  `docs/controller.md`.
- A loaded local engine can be used as a model with one click.

## 15. Inference Optimizer (new)

Both apps have it. The Linux side is checked by an end-to-end run (`optimize_smoke`, by hand;
the gate does not run it); the macOS code has not been built on a Mac yet.

- It runs the `inference-optimisation` skill
  (`github.com/sybil-solutions/inference-optimisation-skill`) against one of your engines.
  The app bundles one pinned copy, checked against the hashes in `skills.sha256` when the app
  is built (OPT1).
- Where: *Optimize…* on each engine row in Settings > Local (Linux: next to *Share*; macOS:
  next to *Share…*), and on the Local page next to *Switch model…*.
- It is disabled, with the reason in its tooltip, when the build carries no skill (a plain
  `cargo build` on Linux, or a macOS build without `macos/build.nu`), when the engine is on
  another machine's controller, or when the engine has no model loaded.
- The dialog asks for a goal (*Single-user decode speed*, *Decode speed with concurrent
  requests*, *Prefill speed*, *Startup time and time to first token*) and a driver model
  (*Default model* or any configured model). It starts a thread in the *Inference Optimizer*
  project, with the skill loaded, whose first prompt names the endpoint's address and model
  (OPT2).
- **Measure only**: it starts and stops no engine (OPT3). Stop ends the thread within 20 s.
- When the run ends, a row under the engine says whether it found a best configuration,
  with *Copy Configuration* (when it did) and *Open Thread*. On Linux these rows last only
  until the app quits.
- Work files: `<data dir>/optimize/<controller>-<port>-<time>/`.
- The controller refuses engine args that force eager mode, disable CUDA graphs or cap
  output, whoever sends them.
- Applying a proposed config (Tune / Apply) is **planned**, not built (OPT5).

## 16. Skills and Skill Distill (new)

Skills are Eukhe's. Use `/skill:<name>` in the composer, or let the agent load one. They
come from the app, the repo, the project, your personal folder or the system.

**Skill Distill** is in both apps (spec SKD1 to SKD4). The Linux side is checked end to end
(`distill_smoke` and the GTK `--smoke`, by hand; the gate runs neither); the macOS code has not
been built on a Mac yet.

- Where: in Settings > Providers, expand a provider: each model row has *Distill Skill…*.
- The dialog asks for the *Task* and a *Teacher* (any other configured model, never the
  student; "larger" is your choice, no size rule is enforced). *Distill* stays disabled until
  you type a task.
- The teacher writes a skill and up to 3 test tasks with checks. The student model then
  tries each task with the skill loaded, and the teacher model judges the result through
  Eukhe's acceptance checks. Up to 3 rounds of feedback.
- The model is marked **Capable** for that skill only if the judge confirmed every check,
  as Eukhe reports it (SKD1). Otherwise it shows **Not capable** with the judge's evidence.
- The Skill Distill list in Settings > Providers shows every distill with its phase, when it
  was judged, *Cancel* while it runs, and *Forget* (removes its label and files).
- The label and skill survive a restart, and new threads on that model load the skill
  (SKD2).
- Distill writes only under `<data dir>/distill/<id>/`, never into your agent's
  `skills/` folder. Cancel stops its threads within 20 s (SKD3). Its threads show under the
  *Skill Distill* project.

## 17. Workflows

Multi-agent work is Eukhe's. Type `/dynamic-workflow` to have the agent split a task over
subagents. Subagents show in the Agents panel, where you can cancel them. `/auto` steers an
autonomous run; `/compact` shrinks the context. Local Studio adds no workflow engine of its
own.

## 18. Computer use

Threads can see and drive desktop windows through Eukhe's `computer_windows`,
`computer_observe` and `computer_act` tools.

- Turn it on in Settings > General > *Computer use for new threads*. It applies to threads
  opened afterwards (CU8).
- Allowed apps are set only by `computer.apps` in Eukhe's global `settings.json`.
- A bar shows the window in use, the newest screenshot and Stop. Each run raises one
  notification (CU4). There are no approval prompts.
- **Linux**: X11 or XWayland windows only. On a pure Wayland session (no X server) Eukhe
  refuses the tools, but Settings shows no warning yet and the switch still turns on
  (CU6, planned). See [Troubleshooting](troubleshooting.md#computer-use-does-nothing-or-is-refused).
- **macOS**: needs Screen Recording, Accessibility and Input Monitoring; the in-app
  permission UI is planned and the macOS path is unverified.

## 19. Browser use (new, Linux)

Threads can open and read web pages in a headless Chromium of their own (spec BR1).

- Turn it on in Settings > General > *Browser use for new threads*. It applies to threads
  opened afterwards.
- It needs Chromium or Google Chrome on `PATH` (or `LOCAL_STUDIO_BROWSER`), `bun`, and the
  browser server installed in your checkout:
  `cd browser && PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 bun install --frozen-lockfile`. Until then
  the switch is greyed out and says what is missing. The Linux release download does not ship
  the server, so use a source build.
- The server is Microsoft's `@playwright/mcp`, run by Eukhe as an MCP server with a fresh
  in-memory profile; the switch runs `eukhe mcp add browser` / `eukhe mcp remove browser`.
  The agent calls it as `mcp/browser/<tool>`.
- Useful for reading docs or checking a `localhost` dev server. It can reach any address,
  local and private ones included. Steps that are not read-only show in the run report.
- The first browser call of a fresh setup sometimes times out after about 30 s; a retry works.
- **macOS**: no switch yet.

## 20. Data and the guide

- Local Studio's own state (autocomplete, sidebar state) lives in its data dir; sessions,
  `auth.json`, `settings.json` and skills live in Eukhe's agent dir.
- `local-studio guide` (Linux) prints `docs/guide.md`, the page for agents working on this
  repo. `/guide` in a thread sends it to the agent.

## Not built

ACP harnesses (Claude Code, Codex), Optimizer Tune / Apply, browser use on macOS, Windows.
