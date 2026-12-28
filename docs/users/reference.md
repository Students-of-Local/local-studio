# Reference

L = Linux (GTK), M = macOS. On Linux, Cmd means Ctrl and Option means Alt.
Features not marked otherwise exist on both. The macOS app is built only on a Mac;
some macOS parts are noted as unbuilt or unverified.

## Onboarding

Shown while no project exists and onboarding is not completed.
L: Welcome dialog (provider status, Add Provider, Add/Clone project, notifications).
M: sheet with steps Welcome, Daemon, Providers, Project, Done.

## Projects

- Add: L sidebar folder+ button (Add Folder, Clone Repository); M File › Add Project, File › Clone Repository.
- Per-project menu (L): New Thread, Remove Project, Project Settings. M: Settings › Project.
- Project Settings has Defaults and Scripts. L can import a `local-studio.json`.
- Project scripts run from the header scripts menu. Worktree-setup scripts run when a thread
  gets a new worktree.

## Threads and the inbox

- One sidebar for all projects, ordered by the last user message. Later writes by the agent,
  renames or opening a thread do not reorder it.
- Shelves: Active, Pinned (L: Move Up/Down), Snoozed (1 hour, this evening, tomorrow, next week,
  custom), Settled, Archive, and an optional Working section (Settings › General › Organization).
- Auto-settle: a thread settles when its pull request merges, and optionally after N inactive days.
- Thread actions, L (right-click a row): Pin, Settle, Snooze, Move Up/Down (pinned), Auto-settle,
  Rename, Regenerate Title, Mark Unread, Fork Thread, New Thread on <branch>, Restart Agent
  Session, Filter by project, Copy (ID, Path, Branch), Project Settings, Archive, Delete.
- Thread actions, M (right-click a sidebar row): New Thread on <branch>, Pin, Settle, Snooze,
  Rename, Regenerate Title, Restart Agent Session, Mark Unread, Filter by project, Auto-settle,
  Copy (Path, Branch, Thread ID), Project Settings, Archive, Delete. The menu bar's Thread menu
  has a shorter list. M has no Fork and no Move Up/Down.
- Bulk actions on marked rows (Cmd-click or Shift-click): L from the bar in the sidebar, M from
  the right-click menu.
- Holding Cmd/Ctrl shows the 1–9 jump hints.
- Threads keep running in the Eukhe daemon after the window closes. The Eukhe TUI sees them.
- Stop and Delete take a running thread off within 20 s, even if its session worker hangs.
- If the daemon on the socket is another Eukhe version than the app bundles, a banner offers
  Restart Daemon.

## Quick Chat

Keep a conversation open in Local Studio while you work in a browser or another app.
Quick Chat brings that same window forward and focuses your draft. It does not read
the page or send a message. Finish any open dialog first.

- **macOS** Choose **Window > Quick Chat** to float the conversation at the upper
  right of the screen under the pointer. Choose **Window > Exit Quick Chat** to
  restore the window. For access from another app, choose **Window > Enable
  ⌃⌥⌘Space for This Session**. Press Control+Option+Command+Space to toggle.
  Choose **Window > Disable ⌃⌥⌘Space** or quit to release the shortcut. If the
  shortcut is taken, the menu still works. Leave Local Studio unhidden and its
  window out of full screen. Toggling back requests focus for the previous app
  only if you have stayed in Quick Chat.
- **Linux** Assign `gapplication action dev.localstudio.LocalStudio quick-chat` to
  a desktop shortcut. With Local Studio running, invoke it to focus the composer.
  Invoke it again to return, even after moving focus within the chat. If the window
  did not come forward, try again. Remove the desktop shortcut to disable it.
  Your compositor controls placement and may decline to raise or lower the
  window, especially on Wayland.

## Composer

- Model picker (Cmd+Shift+M): favorites, hidden models, provider jump Cmd+Shift+Up/Down,
  Cmd+1..9 while open.
- Thinking/effort (Cmd+Shift+E), service tier.
- Workspace: Local (the project folder) or Worktree (Cmd+Shift+X). Default in Settings › General.
- Branch (Cmd+Shift+G).
- Compare Models: fans one prompt out to several models, one thread each (L: "Compare Models
  (fan out)" in the composer options; M: "Run on several models" in the model picker).
- Attach files and images (paperclip button, paste or drop). `@` mentions a file.
- Slash menu: `/model`, `/guide` (sends the agent guide), Eukhe session commands (`/compact`,
  `/refine`, `/auto`, `/remind`, `/force`, `/dynamic-workflow`), prompt templates and
  `/skill:<name>`. Skills are labeled by source: App, Repo, Project, Personal, System.
- Stash the prompt (Cmd+S).
- A prompt sent while a run is going is queued or steers the run (a setting).
  Cmd+Shift+Return sends a queued message now.
- Stop button; context window meter (a setting can hide it).
- Send shortcut setting; vim mode (Settings › General › Keyboard).

## Autocomplete

Ghost text from words in prompts you sent. It never learns slash commands, inline code,
code-shaped tokens, or pastes over 40 lines or 4000 characters. Tab accepts. Typing past a ghost
refuses that word, and it stops being offered. Stored in `autocomplete.json` in the data dir.
Toggle: Settings › General › Autocomplete. The macOS half is written but not yet built or
checked on a Mac.

## Search

- Thread search: the sidebar Search field (L: Ctrl+F, or the palette's "Search threads";
  M: View › Focus › Search Threads). Matches title, project and message text, inside words and with
  typos (about one per four letters), best first. Built to answer in under 16 ms at 5 000 threads.
- Go to file: Cmd+P. Search project contents: Cmd+Shift+F.

## Timeline

- Tool cards for read, edit, command, web, agent and computer steps.
- Markdown replies; Copy gives the exact text. Edit from Here, Scroll to end.
- Image thumbnails open on click. After a restart they show "Image not loaded · Load".
- Subagents show in the Agents panel, with Cancel Subagent. A notice marks compaction.

## Diff, Undo and the run report

These are Eukhe's features.

- The newest prompt's turn summary row offers Diff and Undo.
- Diff shows everything that changed in the project since that prompt started.
- Undo asks first, then restores the whole project to that point: your own edits and other
  threads' files too. It names steps it cannot undo. It is refused while a run is going.
  Each Undo steps one prompt further back. Cmd+Z outside text fields.
- A run that did anything outside the project ends with a run report row listing those steps.
  A run that stayed inside has none.

## Right panel

Toggle: Cmd+Option+B. Tabs: Ctrl+Cmd+Left/Right (L: Ctrl+Super+Left/Right). Surfaces:

- Browser: a manual preview (L WebKitGTK, M WKWebView). Cmd+Shift+J; reload Cmd+R; address
  Cmd+L; zoom Cmd+= / Cmd+- / Cmd+0. The agent does not drive it; browser use (below) gives
  the agent a separate browser of its own.
- Terminal.
- Files: read-only, confined to the project.
- Diff (Cmd+D): stacked or split, hide whitespace.
- Pull requests.
- Agents (subagents).
- Device: iOS simulators (`xcrun simctl`, macOS) and Android emulators or devices (`adb`).

## Terminals

Real PTYs, emulated by libghostty-vt in the core. Cmd+J toggles the bottom drawer. With a terminal
focused: split Cmd+D / Cmd+Shift+D, new Cmd+N, close Cmd+W. The L drawer also takes
Ctrl+Shift+T/D/E/W/C/V/A. Context menu: Add to Chat, Copy, Paste, Copy Recent Output.
Settings: font, scrollback, cursor blink.

## Git and pull requests

- The header split button adapts: Commit, Pull, Push, Publish, Create PR, View PR. Pull moves a
  project folder forward only; in a thread's worktree it merges and marks conflicts in the files.
- A text model writes commit messages and PR text, using the writing style, instructions and
  PR templates in Settings › Source Control.
- Background fetch and auto-pull; merge method; PR link on the thread row; checkout a PR.
- Pull Requests page: L sidebar footer button, M View › Pull Requests.
- Worktrees, each with a jj history of its own (`.jj`); cleanup rules in Settings › Storage.
- Open in Editor: Cmd+O (favorite editor).

## Computer use

Eukhe's tools `computer_windows`, `computer_observe`, `computer_act` let the agent see and drive
app windows.

- Turn on: Settings › General › "Computer use for new threads". It applies to threads opened
  afterwards.
- Allowed apps: only through `computer.apps` in Eukhe's global `settings.json`.
- While it runs, a bar shows the window, the newest screenshot and Stop. One system
  notification per run.
- Linux: X11 or XWayland only. On pure Wayland Eukhe refuses the tools, but Settings shows no
  warning yet (CU6, planned).
- macOS: needs Screen Recording, Accessibility and Input Monitoring. The in-app permission UI
  is planned, and the macOS path is not compiled or verified yet.
- No approval prompts. Safety is what you see, Stop, and the run report.
- Turning it off: an open thread that still has the tools shows that it cannot use them, and
  Eukhe refuses its next call.

## Browser use

L only. Settings › General › Browser use › "Browser use for new threads". With it on, threads
opened afterwards can open and read web pages in a headless Chromium with a fresh, in-memory
profile (Microsoft's Playwright MCP server, run by Eukhe). It is not the Browser panel: you do
not see this browser, you see its steps as tool cards.

- Needs Chromium or Google Chrome on `PATH` (`chromium`, `chromium-browser` or
  `google-chrome`; `LOCAL_STUDIO_BROWSER` names another), `bun`, and the browser server
  installed from a source checkout: `cd browser && PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 bun install
  --frozen-lockfile`. Playwright downloads no browser.
- Otherwise the switch is greyed out and says why: no Chromium or Google Chrome found, `bun` not
  installed, the browser server not installed, or no bundled `eukhe`. The Linux release
  download does not ship the browser server, so there it stays greyed out.
- The switch runs Eukhe's own `eukhe mcp add browser` / `eukhe mcp remove browser`, which edit
  `mcpServers.browser` in Eukhe's `settings.json`. Like computer use, it applies to threads
  opened afterwards.
- The browser may open any address the model asks for, `localhost` and private addresses
  included. Browser steps that are not read-only are listed in the run report.
- The first browser call of a fresh setup sometimes fails with `TimeoutError` after about 30 s;
  asking again works.
- M: no switch.

## Usage

Cmd+U, or L sidebar footer Usage / M View › Usage. Views Cost (c), Tokens (t), Limits (l).
Periods 24 h, 7 d, 30 d, 90 d (Cmd+Shift+1..4). Figures are real tokens and cost from Eukhe sessions.

## Providers

Settings › Providers: API keys for built-in providers (Eukhe `auth.json`, mode 0600); custom
OpenAI-compatible, OpenAI Responses or Anthropic endpoints, with `/v1` discovery, Test
Connection, refresh, rename, remove; one-click use of fleet engines. Subscription sign-in is in
the `eukhe` TUI with `/login`.

## Local page and fleet

- Settings › Local: controller URL, fleet key, start the bundled controller, machines,
  tailnet Deploy/Connect, registry Download, Share to the registry.
- Local page: per machine decode tok/s, first-token time, requests in flight, KV cache, GPUs,
  memory, power, a 24-hour chart, a year of daily tokens, Switch model…, Optimize… (see
  [Inference Optimizer](#inference-optimizer)), Stop model….
- Each engine shows loaded, stale (slow or silent), unreachable, or no model loaded.
- More: [docs/controller.md](../controller.md).

## Settings pages

Open with Cmd+,.

- L: General (project defaults, computer use, browser use, organization, behavior incl.
  notifications and autocomplete, keyboard/vim, projects, confirmations, text generation,
  about/version, legacy, diagnostics/Python kernel), Appearance (theme, interface, SnapShots,
  typography), Keybindings, Providers (incl. Skill Distill), Source Control,
  Storage, Local, Phone, Archive.
- M: General, Appearance, Keybindings, SnapShots, Providers (incl. Skill Distill), Local,
  Connections (Eukhe daemon), Phone, Project, Source Control, Storage, Archive.
- Phone (both): remote access, pairing, paired phones and your own Cloudflare Tunnel. See
  [Your phone](phone.md).

## Command palette and keyboard navigation

Cmd+K opens the palette. F6 / Shift+F6 or Cmd+Option+Left/Right move focus between sidebar,
timeline, composer, panel and terminal. Cmd+L focuses the composer. Cmd+[ / ] go back and forward.
Cmd+C copies the focused timeline message. Vim keys: Settings › General › Keyboard.

## Themes and SnapShots

Built-in gildrb theme, custom and imported themes, Theme Editor (Cmd+Option+Shift+T), cycle
appearance (Cmd+Option+Shift+A), choose theme (Cmd+Option+A).
SnapShots: Cmd+Option+Shift+S captures a window into the composer, optionally with its text
(L Settings › Appearance › SnapShots; M Settings › SnapShots).

## Python kernel and guide

Eukhe fetches its Python kernel at first launch (banner with Retry; Settings › General ›
Diagnostics). `local-studio guide` (Linux) prints `docs/guide.md`, the page for agents working on
this repo; `/guide` sends it to a thread.

## New features

Both apps have these. The Linux side is checked by end-to-end runs; the macOS code has not been
built on a Mac yet.

### Skill Distill

- Settings › Providers: expand a provider; each model row has "Distill Skill…". The dialog
  asks for a Task and a Teacher (any other configured model, never the student; "larger" is
  your choice, no size rule is enforced). Distill stays disabled until the task is typed.
- The teacher writes a skill and up to 3 tries. The student model runs each try with the skill
  loaded, and the teacher model judges it through Eukhe's checks. A refuted try goes back to
  the teacher, at most 3 rounds.
- The Skill Distill list in Settings › Providers shows each distill's phase: "The teacher is
  writing the skill · round N", "The student is trying task N of M · round N", "Capable · N
  checks confirmed", "Not capable" with the judge's evidence, "Failed: …" or "Cancelled", and
  how long ago it was judged. Cancel (while it runs) ends it within 20 s; Forget (asks first)
  removes its skill and label.
- Capable only if every check of the try was confirmed, as Eukhe reports it.
- The label and skill survive restarts, and new threads on that model load the skill.
- Distill writes only under `<data dir>/distill/<id>/`, never into your agent's `skills/`.
  Its threads are in the "Skill Distill" project.

### Inference Optimizer

- "Optimize…" on each engine row in Settings › Local (L next to Share; M next to Share…), and
  on the Local page next to Switch model….
- Disabled, with the reason in its tooltip: "This build carries no inference-optimisation
  skill." (a build made without `linux/bundle.nu` or `macos/build.nu`), "The optimizer measures
  only engines on this machine." (an engine of another machine's controller), or "Load a model
  on this engine first."
- The app bundles one copy of the `inference-optimisation` skill, checked against hashes
  committed in the repo.
- The dialog asks for a Goal (Single-user decode speed, Decode speed with concurrent requests,
  Prefill speed, Startup time and time to first token) and a Driver model ("Default model" or
  any configured model).
- A thread on the driver model in the "Inference Optimizer" project measures the engine with
  the skill. It starts and stops no engine, and is told never to force eager mode, disable CUDA
  graphs, cap output or publish anything. Stop ends it within 20 s. While it runs the button
  reads "Optimizing…".
- The result row under the engine says whether it found a best configuration, with Copy
  Configuration (when it did) and Open Thread. L keeps these rows only until the app quits.
- Work files: `<data dir>/optimize/<controller>-<port>-<time>/`.
- Applying the result (Tune / Apply) is planned, not built.

## Not built

ACP harnesses (Claude Code, Codex), Optimizer Tune / Apply, browser use on macOS, Windows.

## All default shortcuts

Edit them in Settings › Keybindings. "When" is the context the shortcut needs.

| Command | Linux | macOS | When |
|---|---|---|---|
| `sidebar.toggle` | Ctrl+b | ⌘b |  |
| `navigation.back` | Ctrl+[ | ⌘[ | !terminalFocus |
| `navigation.forward` | Ctrl+] | ⌘] | !terminalFocus |
| `focus.next` | Ctrl+Alt+right | ⌘⌥right |  |
| `focus.previous` | Ctrl+Alt+left | ⌘⌥left |  |
| `focus.cycle` | f6 | f6 |  |
| `focus.cycleBack` | shift+f6 | ⇧f6 |  |
| `focus.composer` | Ctrl+l | ⌘l | !terminalFocus |
| `rightPanel.previousTab` | Ctrl+Super+left | ⌃⌘left |  |
| `rightPanel.nextTab` | Ctrl+Super+right | ⌃⌘right |  |
| `terminal.toggle` | Ctrl+j | ⌘j |  |
| `rightPanel.toggle` | Ctrl+Alt+b | ⌘⌥b |  |
| `terminal.split` | Ctrl+d | ⌘d | terminalFocus |
| `terminal.splitVertical` | Ctrl+shift+d | ⌘⇧d | terminalFocus |
| `terminal.new` | Ctrl+n | ⌘n | terminalFocus |
| `terminal.close` | Ctrl+w | ⌘w | terminalFocus |
| `rightPanel.close` | Ctrl+w | ⌘w | !terminalFocus |
| `thread.close` | Ctrl+w | ⌘w | !terminalFocus |
| `diff.toggle` | Ctrl+d | ⌘d | !terminalFocus |
| `preview.toggle` | Ctrl+shift+j | ⌘⇧j |  |
| `preview.refresh` | Ctrl+r | ⌘r | previewFocus |
| `preview.focusUrl` | Ctrl+l | ⌘l | previewFocus |
| `preview.zoomIn` | Ctrl+= | ⌘= | previewFocus |
| `preview.zoomOut` | Ctrl+- | ⌘- | previewFocus |
| `preview.resetZoom` | Ctrl+0 | ⌘0 | previewFocus |
| `commandPalette.toggle` | Ctrl+k | ⌘k | !terminalFocus |
| `filePicker.toggle` | Ctrl+p | ⌘p | !terminalFocus |
| `projectSearch.toggle` | Ctrl+shift+f | ⌘⇧f | !terminalFocus |
| `usage.open` | Ctrl+u | ⌘u | !terminalFocus |
| `theme.select` | Ctrl+Alt+a | ⌘⌥a | !terminalFocus |
| `appearance.cycle` | Ctrl+Alt+shift+a | ⌘⌥⇧a | !terminalFocus |
| `themeEditor.toggle` | Ctrl+Alt+shift+t | ⌘⌥⇧t |  |
| `composer.stash` | Ctrl+s | ⌘s | !terminalFocus |
| `thread.steerQueuedMessage` | Ctrl+shift+return | ⌘⇧return | !terminalFocus |
| `chat.new` | Ctrl+n | ⌘n | !terminalFocus |
| `chat.newLocal` | Ctrl+shift+n | ⌘⇧n | !terminalFocus |
| `chat.newWithoutProject` | Ctrl+Alt+n | ⌘⌥n | !terminalFocus |
| `chat.newTab` | Ctrl+t | ⌘t |  |
| `modelPicker.toggle` | Ctrl+shift+m | ⌘⇧m | !terminalFocus |
| `composer.effort` | Ctrl+shift+e | ⌘⇧e | !terminalFocus |
| `composer.workspace` | Ctrl+shift+x | ⌘⇧x | !terminalFocus |
| `composer.branch` | Ctrl+shift+g | ⌘⇧g | !terminalFocus |
| `composer.previousWorktree` | Ctrl+shift+l | ⌘⇧l | !terminalFocus |
| `pullRequest.copyNumber` | Ctrl+shift+k | ⌘⇧k | !terminalFocus |
| `modelPicker.previousProvider` | Ctrl+shift+up | ⌘⇧up | modelPickerOpen |
| `modelPicker.nextProvider` | Ctrl+shift+down | ⌘⇧down | modelPickerOpen |
| `editor.openFavorite` | Ctrl+o | ⌘o |  |
| `thread.previous` | Ctrl+shift+[ | ⌘⇧[ |  |
| `thread.next` | Ctrl+shift+] | ⌘⇧] |  |
| `thread.recentNext` | ctrl+tab | ⌃tab |  |
| `thread.recentPrevious` | ctrl+shift+tab | ⌃⇧tab |  |
| `timeline.copyMessage` | Ctrl+c | ⌘c | timelineFocus |
| `thread.copyReference` | Ctrl+shift+c | ⌘⇧c | !terminalFocus |
| `thread.settle` | Ctrl+shift+s | ⌘⇧s | !terminalFocus |
| `thread.pin` | Ctrl+shift+p | ⌘⇧p | !terminalFocus |
| `thread.undo` | Ctrl+z | ⌘z | !terminalFocus && !editableFocus |
| `thread.jump.1` | Ctrl+1 | ⌘1 | isDesktop |
| `thread.jump.2` | Ctrl+2 | ⌘2 | isDesktop |
| `thread.jump.3` | Ctrl+3 | ⌘3 | isDesktop |
| `thread.jump.4` | Ctrl+4 | ⌘4 | isDesktop |
| `thread.jump.5` | Ctrl+5 | ⌘5 | isDesktop |
| `thread.jump.6` | Ctrl+6 | ⌘6 | isDesktop |
| `thread.jump.7` | Ctrl+7 | ⌘7 | isDesktop |
| `thread.jump.8` | Ctrl+8 | ⌘8 | isDesktop |
| `thread.jump.9` | Ctrl+9 | ⌘9 | isDesktop |
| `modelPicker.jump.1` | Ctrl+1 | ⌘1 | modelPickerOpen && isDesktop |
| `modelPicker.jump.2` | Ctrl+2 | ⌘2 | modelPickerOpen && isDesktop |
| `modelPicker.jump.3` | Ctrl+3 | ⌘3 | modelPickerOpen && isDesktop |
| `modelPicker.jump.4` | Ctrl+4 | ⌘4 | modelPickerOpen && isDesktop |
| `modelPicker.jump.5` | Ctrl+5 | ⌘5 | modelPickerOpen && isDesktop |
| `modelPicker.jump.6` | Ctrl+6 | ⌘6 | modelPickerOpen && isDesktop |
| `modelPicker.jump.7` | Ctrl+7 | ⌘7 | modelPickerOpen && isDesktop |
| `modelPicker.jump.8` | Ctrl+8 | ⌘8 | modelPickerOpen && isDesktop |
| `modelPicker.jump.9` | Ctrl+9 | ⌘9 | modelPickerOpen && isDesktop |
| `usage.cost` | c | c | usagePageOpen |
| `usage.tokens` | t | t | usagePageOpen |
| `usage.limits` | l | l | usagePageOpen |
| `usage.period.day` | Ctrl+shift+1 | ⌘⇧1 | usagePageOpen |
| `usage.period.week` | Ctrl+shift+2 | ⌘⇧2 | usagePageOpen |
| `usage.period.month` | Ctrl+shift+3 | ⌘⇧3 | usagePageOpen |
| `usage.period.quarter` | Ctrl+shift+4 | ⌘⇧4 | usagePageOpen |
| `snapshot.capture` | Ctrl+Alt+shift+s | ⌘⌥⇧s |  |
