# Local Studio for researchers

This page is for people who run experiments with models: compare them, measure them,
analyse data with an agent, and want a record of what happened.

Linux means the GTK app (`linux/`). macOS means the SwiftUI app (`macos/`). On Linux,
Cmd is Ctrl and Option is Alt. Features marked **new** landed recently: their end-to-end
checks have passed on Linux, run by hand, but no gate check runs them on every change. The
macOS code for them has not been built on a Mac.

## 1. How a run is recorded

- Every thread is an Eukhe session. The Eukhe daemon runs outside the app window
  (`eukhe --mode daemon`). The app is a client of it.
- A transcript is Eukhe's session file. The app shows it; it does not keep its own copy.
  The Eukhe terminal UI sees the same sessions.
- The app bundles the `eukhe` binary of one pinned release. The tag is in the root
  `Cargo.toml`, and the archive hashes are in `eukhe.sha256`. A build fails if the
  bundled binary differs from those hashes. So a given Local Studio version always runs
  the same engine version.
- A release download comes with `SHA256SUMS` and `release.json` (version, tag, commit and
  each file's sha256), and `gh attestation verify <file> --repo Students-of-Local/local-studio`
  checks that GitHub's release workflow built it from this repo
  ([Getting started](getting-started.md#verify-a-download)).

### Reproducibility notes

- Record the Local Studio version (Settings > General > About) and the model id shown in
  the composer's model picker. Together they fix the harness and the model name.
- Thinking or effort level is part of the run (Cmd+Shift+E). Note it.
- A model's output is not deterministic. The app records what happened; it does not make
  runs repeat exactly.
- The run report row lists steps the agent took outside the project (spec CNV6). Diff
  shows everything that changed in the project since the newest prompt started.
- Which claims are checked: the gate's `smokes` check runs the end-to-end checks `smoke`,
  `workspace_smoke`, `working_smoke`, `durable_smoke`, `order_smoke`, `stuck_smoke`,
  `providers_smoke` and `search_smoke` (and `computer_smoke` on Linux) before a change lands.
  It does not run `local_smoke`, `distill_smoke`, `optimize_smoke`, `browser_smoke` or the
  app's own GUI smokes. The last three core smokes passed on Linux when run by hand, so treat
  what only those cover as checked once, not on every change.

## 2. Durability

- Quitting the app mid-turn does not stop the turn. The reopened app shows the tool
  output and the reply (spec DUR1, checked by `durable_smoke`).
- Projects, titles, pins, archive, hidden models, settings and keybindings survive a
  restart (DUR2).
- Stop takes a running thread out of Working within 20 s, with the daemon agreeing.
  Delete removes it (RUN2 to RUN4).
- If the daemon version does not match the app, a Restart Daemon banner shows.

Long jobs (training scripts, benchmarks) can run in a thread and keep running after you
close the window. They do stop if the daemon or the machine stops.

## 3. Models and providers

Settings > Providers:

- API keys for built-in providers. They are stored in Eukhe's `auth.json` (mode 0600).
- Custom endpoints: OpenAI-compatible, OpenAI Responses, or Anthropic. The app discovers
  `/v1` and offers Test Connection, refresh, rename and remove.
- One-click use of engines from your Local fleet.
- Subscription sign-in happens in the `eukhe` terminal UI with `/login`.

Removing a provider you added leaves `models.json` and `auth.json` as they were (DUR3).

### Comparing models

In the composer, Compare Models (fan out) sends one prompt to several models. Each model
gets its own thread, so each answer has its own transcript and usage. On Linux it is in
the composer options menu (`linux/src/options.rs`); on macOS it is "Run on several models"
in the model picker (Cmd-click to add models).

## 4. The Local fleet

The Local controller (`controller/`, Bun, port 18091) finds local inference engines,
gateways a fleet of machines, and launches models from a registry. Background:
`docs/controller.md`.

Settings > Local (both platforms):

- Controller URL and fleet key.
- Start the bundled controller. It needs `bun` on `PATH`.
- Machines, tailnet Deploy / Connect, registry Download, and Share to the registry.

The Local page (Linux: the server button in the sidebar footer, or Open Local in
Settings > Local; macOS: View > Local) shows per machine:

- decode tokens per second, time to first token, requests in flight, KV cache use;
- GPUs, memory and power;
- a 24 h chart and a year of daily tokens;
- Switch model… and Stop model….

Live numbers come from the engine's own `/metrics` and `nvidia-smi` (LOC3). Engine
states are loaded, loaded but stale, unreachable, or no model loaded (LOC1, LOC2). A
slow engine stays loaded; a silent one turns stale, then unreachable.

The controller passes native inference requests through unchanged. It never disables
CUDA graphs, forces eager mode or caps output on vLLM or SGLang.

`local_smoke` checks the Local page states. It is not yet run by the gate.

## 5. Inference Optimizer (new)

The Inference Optimizer runs the `inference-optimisation` skill
(github.com/sybil-solutions/inference-optimisation-skill) against one of your engines.
`optimize_smoke` checks it with a stub engine; the gate does not run it.

- Where: Optimize… on each engine row in Settings > Local (Linux: next to Share; macOS:
  next to Share…), and on the Local page next to Switch model….
- The app bundles one copy of the skill, pinned to one commit, and a build fails if any of
  its files differs from the hashes in `skills.sha256` (OPT1).
- The button is disabled, with the reason in its tooltip, when the build carries no skill
  (a build made without `linux/bundle.nu` or `macos/build.nu`), the engine belongs to another
  machine's controller, or the engine has no model loaded.
- The dialog asks for a goal (Single-user decode speed, Decode speed with concurrent
  requests, Prefill speed, or Startup time and time to first token) and a driver model, the
  model that runs the agent ("Default model" or any configured model).
- It starts a thread in the "Inference Optimizer" project. Its session has the skill
  loaded, and its first prompt names the endpoint's address and model as the controller
  reports them (spec OPT2).
- Scope is Measure only. It starts and stops no engine. Stop takes the thread off within
  20 s (OPT3). The thread is told never to use `--enforce-eager`, disable CUDA graphs or
  cap output, and never to publish anything.
- The result is the best configuration the skill wrote to `best-config.json`. A row under
  the engine shows it, with Copy Configuration and Open Thread; a run that wrote none says
  so, and a failed run says it failed. On Linux these rows last only until the app quits;
  the thread stays.
- Work files live in `<data dir>/optimize/<controller>-<port>-<time>/`.

The controller refuses extra engine arguments that force eager mode, disable CUDA graphs
or cap output, whoever sends them (a guard checked by `local_smoke`, which the gate does
not run).

Not built yet: Tune mode and an Apply button that relaunch the engine with proposed
arguments (OPT5, planned).

## 6. Skill Distill and capable models (new)

Skill Distill asks a larger model (the teacher) to write a skill for a task, then tests
whether a smaller model (the student) can do the task with that skill. `distill_smoke`
checks the flow and the GTK smoke drives the Linux dialog and list; the gate runs neither.

- Where: in Settings > Providers, expand a provider; each model row has Distill Skill….
- The dialog asks for the Task and the Teacher, any other configured model. "Larger" is
  your choice; no size rule is enforced.
- Flow: the teacher writes `SKILL.md` and up to 3 test tasks, each with a condition and
  the evidence to look for. Each task runs in a student thread with the skill loaded.
  The teacher model judges each check through Eukhe's acceptance checks. If a check is
  refuted, the evidence goes back to the teacher, for at most 3 rounds.
- Result: **Capable** only if the judge confirmed every check, exactly as Eukhe reports
  for that student session (SKD1). Otherwise **Not capable**, with the judge's evidence.
  The Skill Distill list in Settings > Providers shows each run with its phase, how long
  ago it was judged, Cancel while it runs and Forget. Open the student threads in the
  "Skill Distill" project to read the run behind a label.
- The label and skill survive a restart. New threads on that model get the skill loaded
  (SKD2). The label is per model and skill.
- Distill writes only inside `<data dir>/distill/<id>/`. It never changes your agent
  folder's `skills/`. Cancel takes its threads off within 20 s (SKD3). Forget removes the
  label and the folder.

How to read a label as a research result:

- It is a pass on the teacher's own checks, judged by the teacher, on at most 3 tasks.
  It is not a benchmark score.
- Open the student threads and read the evidence before you rely on it.
- The end-to-end check uses the same small model as teacher and student, so it proves
  the flow, not that a small model learns from a large one.

## 7. Browser use for literature and data (new, Linux)

Settings > General > Browser use for new threads lets threads opened afterwards open and
read web pages in a headless Chromium with a fresh profile, so the agent can read a paper's
page or a dataset's documentation. It needs Chromium or Google Chrome, `bun`, and the browser
server installed in a source checkout (`browser/`); otherwise the switch is greyed out with
the reason. The release download does not include the server, and macOS has no switch. Pages
the agent read show in its tool cards; the agent may open any address, local ones included.

## 8. Usage and cost

Open with Cmd+U (Linux: Usage button in the sidebar footer; macOS: View > Usage).

- Views: Cost (`c`), Tokens (`t`), Limits (`l`).
- Periods: 24h, 7d, 30d, 90d (Cmd+Shift+1 to 4).
- Numbers are the real tokens and cost from Eukhe sessions. Read plus written equals
  the total, and the per-day values sum to it (CNV5).

For local engines, the Local page has throughput and daily tokens per machine.

## 9. Data analysis in a project

- Add the folder with your data as a project (Linux: folder+ button in the sidebar;
  macOS: File > Add Project).
- The agent reads and runs code in the project. It is not sandboxed: commands run as you.
- Eukhe fetches a Python kernel at first launch (a banner offers Retry if it fails).
  State and Install are in Settings > General > Diagnostics.
- The Files panel is read-only and confined to the project (WSP1). The Terminal panel and
  the bottom drawer (Cmd+J) are real terminals.
- Image outputs show as thumbnails in the timeline. After a restart a thumbnail shows
  "Image not loaded · Load".
- Undo restores the whole project to the start of the newest prompt, including files you
  or other threads changed since. Keep raw data under version control or outside the
  project if you cannot lose it. Undo is refused while a run is going.

## 10. Searching across threads

- The sidebar Search field (Linux: Ctrl+F or "Search threads" in the palette; macOS:
  View > Focus > Search Threads) matches titles, project names and message text, inside
  words and with typos, ranked.
- With 5 000 threads, a query is answered within 16 ms, and the list is searchable within
  10 s of start (SRCH1 to SRCH3, checked by `search_smoke`).
- Go to file (Cmd+P) and Search project contents (Cmd+Shift+F) search inside a project.
- The sidebar is ordered by last user message (ORD1, ORD2), so a finished long run does
  not jump to the top.

## 11. Where data lives

- Sessions and transcripts: Eukhe's session files in its agent dir.
- Providers: Eukhe's `models.json` and `auth.json`.
- Local Studio state: its data dir, including `autocomplete.json`, `distill/` and
  `optimize/` (new).
- The Local controller keeps its own data root.

## 12. Not built

ACP harnesses (Claude Code, Codex), Optimizer Tune / Apply, browser use on macOS, and
Windows. The macOS code for Skill Distill and the Optimizer has not been built on a Mac yet.
