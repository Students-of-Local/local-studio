# Local Studio guide

Everything an agent needs to work on Local Studio, on one page. Print it with
`local-studio guide` (Linux), or type `/guide` in a thread to give its agent
this file as context (`/guide <text>` adds your text after it). The file is
`docs/guide.md`; the core compiles it in (`core/src/lib.rs:GUIDE`), so the
command and the binary carry exactly this text.

This is a map, not the law. The rules are `AGENTS.md`, `linux/AGENTS.md` and
`macos/AGENTS.md`; what must be true is `spec/README.md` and the area files
beside it. When this page and those disagree, they win: fix this page.

## 1. What it is

Native desktop clients for coding agents on local and cloud models. The agent
engine is Eukhe; Local Studio adds native windows, an inbox across projects
and a local-LLM fleet.

```
 macOS app (Swift, AppKit/SwiftUI)        Linux app (Rust, GTK4 + libadwaita)
   macos/ --UniFFI--> kit/                  linux/ --plain crate dependency--
                        \                  /
                  core/  (crate local-studio-core: every decision)
                    |    calls decide/ (crate decide, proven with Anneal)
                    |
        eukhe-client, versioned eukhe.daemon protocol over a Unix socket
                    |
        eukhe --mode daemon (supervisor + one worker per session; outlives the app)
                    |
        providers, tools, sessions on disk          controller/ (Bun, port 18091)
```

- Eukhe is the engine, as libghostty is Ghostty's: sessions, storage, tools,
  memory, inference, undo, computer use. Local Studio never reimplements any
  of it. A change Eukhe needs lands in the eukhe repo and arrives here by
  moving the pin (section 9).
- The daemon runs out of process. `core/src/daemon.rs` starts it through
  `eukhe-client`'s `ProcessLauncher` on Eukhe's socket path
  (`$EUKHE_DAEMON_SOCKET`, else Eukhe's default). A crash in the engine never
  takes a window down, a running turn survives the app quitting, and every
  Eukhe frontend (the TUI too) can attach to the same session.
- `core/` holds all logic both GUIs need: the inbox (threads of every
  project), transcripts, run state, git, files, terminals (libghostty-vt),
  syntax highlighting, usage, settings, providers, the Local fleet client.
- A GUI only draws. It calls `Studio` methods, which are fire-and-forget and
  return nothing. The core pushes `Update`s into a mailbox and calls
  `Waker.wake()`; the GUI then calls `Studio.tick()` on its main thread and
  applies the drained `Update`s (`linux/src/core.rs`,
  `macos/Sources/Features/Studio/Core.swift`). An answer to a request carries
  the request id the GUI chose (`Update::RequestDone`, `RequestFailed`, or a
  typed update such as `Commands { request, .. }`).
- Other harnesses (Claude Code, Codex) are meant to connect over the Agent
  Client Protocol through one ACP client in `core/`, each harness being a
  launch command for its ACP adapter. That client is not built yet
  (`spec/README.md`, Unchecked). Never write per-harness drivers or parse a
  CLI's own output.
- `controller/` is the local-LLM controller (Bun, port 18091): engine
  discovery, fleet gateway, registry launches. The core talks to it over HTTP
  and can start a bundled copy on its own data root (`docs/controller.md`).

| Path | What |
| --- | --- |
| `core/src/studio.rs` | `Studio`, the command loop, threads, daemon events, run routing |
| `core/src/model.rs` | Every type the GUIs see: `Update`, `Item`, `ItemKind`, `ThreadRow`, `ComputerUse` |
| `core/src/transcript.rs` | Folds Eukhe session events into `Item`s and `TranscriptOp`s; run report rows |
| `core/src/threads.rs` | Sidebar rows and their order |
| `core/src/skills.rs` | Slash commands, skills, templates; `/guide` |
| `core/src/computer.rs` | Which tool calls are computer use, and their window label |
| `core/src/workspace/` | Projects, git, files, terminals, providers, settings, usage, Local page |
| `core/examples/` | The end-to-end smokes (section 7) |
| `decide/src/lib.rs` | The run decisions, proven (section 5) |
| `linux/src/` | GTK app: `app.rs` routes updates; `smoke.rs`, `snapshot.rs`, fixtures and scenes |
| `macos/Sources/` | SwiftUI app: `macos/Sources/App/` (smokes), `Features/<Area>/`, `macos/Sources/Design/` |
| `kit/` | The core as a static library with Swift bindings (`LocalStudioKit`) |
| `spec/` | The laws and every checked behavior |
| `gate.nu` | The gate: hooks, checks, selftest |
| `eukhe.nu`, `eukhe.sha256` | The Eukhe pin and its committed hashes |
| `release.nu`, `assets.json` | Release assets |

## 2. The laws

The owner keeps a few big laws instead of many small ones. Each states one
thing true of the whole product; every requirement row in `spec/` serves
exactly one, and a check exists only because some wrong build fails it.

| Law | Short form |
| --- | --- |
| L1 Truth | What the app shows of a session, a repository or an engine is what Eukhe, git or that engine reports, within a stated bound. Every decision is made once in `core/`; a GUI only draws, so both GUIs show the same state. |
| L2 Durability | No user work is lost when a GUI or the core dies, quits or restarts: a running turn keeps running, nothing is replayed, everything set up is still there. |
| L4 Provenance | Every byte the app downloads or executes is verified against a hash committed in this repo. |
| L5 Control | Neither the agent nor the app reaches beyond what the user allowed (apps, the project folder, consequential actions, the one file a key is stored in), and the user can always stop it within 20 s. |

L3 (one core) is now part of L1 and L6 (secrets) part of L5; those ids are
retired, never reused. `spec/README.md` says where each law holds today and
where it does not (Status today, Unchecked, Open owner decisions). Read those
before you claim a law holds.

A row is an id (`<AREA><n>`: ORD, RUN, DUR, CNV, PRV, LOC, WSP, GUI, CU, REL,
G), one sentence a user can check, its law, and the check a wrong build
fails. Kinds of check, with one example each:

- Type: GUI1, `Update` is matched with no wildcard arm in
  `linux/src/app.rs:apply_one` and no `default` in
  `macos/Sources/Features/Studio/StudioStore.swift:apply`; a new variant
  breaks both builds until both draw it.
- Lint: `unwrap_used`, `expect_used` and `unsafe_code` are denied in both
  workspaces (`Cargo.toml`, `linux/Cargo.toml`).
- Smoke: RUN2, `core/examples/stuck_smoke.rs:drive` requires Stop to take a
  real `sleep 90` step out of Working within 20 s, the daemon agreeing.
- Proof: RUN6, `decide/proof/Spec.lean:runEndsOnce`.
- Gate rule: G10, `check-version` in `gate.nu`.

Not allowed: a row no wrong build fails; a law or check weakened to make
something pass; a behavior in a row with no check (it goes under Unchecked);
code for a PLANNED row before its check lands (PLANNED rows live only in an
area file that allows them, such as `spec/computer-use.md`).

The gate has three laws of its own, printed by `nu gate.nu`: exact (what
lands is exactly the tree that was judged), ran (no check counts as passed
unless it ran), sound (a change that breaks an `AGENTS.md` rule, a build or a
documented end-to-end flow on either OS is rejected). They are about the
gate, not the product (`spec/gate.md`).

## 3. How to change behavior

1. Find the row in `spec/README.md` or an area file (`spec/computer-use.md`,
   `spec/release.md`, `spec/gate.md`) and edit it first: the new sentence,
   its law, its check. A new behavior gets a row, or goes under Unchecked.
2. Make the wrong state unrepresentable. States are enums, errors are
   `Result`, matches have no wildcard arm: `ComputerAccess` (`Offered`,
   `NotOffered`, `Unknown`), `ComputerUse` (`Idle`, `Driving`), `decide::Phase`
   (`Idle`, `Sent`, `Open`). No pair of booleans that can disagree.
3. Put the decision in `core/`. A GUI never ports core logic; it draws
   `Update`s and calls `Studio`. A new `Update` variant must be drawn by both
   GUIs or neither compiles.
4. No unit tests, no test scripts, no code comments (the gate rejects added
   comments in `.rs`, `.swift`, `.ts`, `.mjs`, `.nu`, `.lean` files). Laws are
   proven only with Anneal; the other checks are the smokes, and a new smoke
   only for a new boundary (process, protocol, file format). Otherwise extend
   an existing smoke function.
5. Least maintenance: reuse Eukhe, ACP adapters and existing crates; never
   copy another project's code in. One change per PR, rebased on main.
6. Verify by building the real binaries and using the app (sections 7, 8).
   Commit with a one-line message; pre-commit runs `nu gate.nu fast`. Do not
   write the PR description: give the owner what they need to write it.

Also: never stop a process you did not start; never write the owner's
private models into the repo; controller inference requests stay passthrough
(never force eager, disable CUDA graphs or cap output on vLLM or SGLang);
checks never touch real user state (section 11).

### Rust

The owner's rules for every line of Rust you write or touch:

- Borrow by default: take `&str`, `&[T]`, `&Path`, `&T`; take `String`,
  `Vec<T>` or `T` only to store it, the caller moving it in. Return borrows
  tied to the input; `Cow<'a, str>` when mostly borrowed.
- Fix a borrow error by restructuring (split borrows, `mem::take`,
  `mem::replace`, `Option::take`, `entry()`, `into_iter()`), never with
  `.clone()`, `.to_string()` or `.to_owned()`. Clone only an `Arc` handle
  (`Arc::clone(&x)`), a `Copy` value, or data that must outlive its source.
- No `Box` by habit. `Arc<str>` and `Arc<[T]>`, not `Arc<String>` or
  `Arc<Vec<T>>`. `&'static str` or `const` for literals.
- Collect once, `with_capacity` when the size is known. Build output in one
  buffer with `Display` and `write!`.
- Parse strings once at the edge into enums (serde `rename_all` or `tag`,
  `FromStr` and `Display`) and match the enums inside; never compare a kind,
  mode or event with `== "literal"`. Typed serde with `#[serde(borrow)]`
  over `serde_json::Value`, which is only for opaque passthrough. Parse with
  std: `split_once`, `strip_prefix`, `char_indices`, `parse::<T>`,
  `eq_ignore_ascii_case`, byte slice patterns, `memchr` on hot paths.
- No bare `unwrap` or `expect`; errors are enums with `From`. Newtypes over
  primitives. Private by default. Small enums and newtypes derive `Copy` and
  pass by value. No code comments.

## 4. The core in practice

`Studio::new(StudioConfig, Arc<dyn Waker>)` starts the core. `StudioConfig`
names the socket, the session dir, the data dir, how to launch the daemon
(`DaemonLaunch`) and the bundled controller's entry file. Calls on `Studio`
include `add_project`, `start_thread`, `start_threads` (fan-out), `send`,
`abort`, `delete_thread`, `edit_from_here`, `fork_thread`, `compact`,
`set_model`, `list_commands`, `list_skills`, `set_computer_use`,
`load_tool_image`, `undo_turn`, `turn_diff`, `restart_daemon`, `shutdown`;
the workspace calls (git, files, terminals, providers, usage, Local) are in
`core/src/workspace/api.rs`.

Threads. A thread is one Eukhe session. The sidebar's Active list is ordered
by last user message, newest first, and nothing else reorders it (ORD1,
ORD2). The core follows a thread through live events while it is attached and
through the daemon's roster rows while it is not.

Run state. Whether a thread is Working, and when a run is reported finished
or never started, is decided by `decide::Run::step`, which
`core/src/studio.rs` feeds with what it saw (`decide::Seen`: the send, start
and end events, attach and re-attach snapshots, roster rows, the 30 s start
grace `START_GRACE`, the thread being released). A run's end is shown exactly
once, whatever order those arrive in (RUN5 by smoke, RUN6 by proof). Stop is
`abort`; a run that has not ended after `STOP_GRACE` (5 s) gets its worker
stopped.

Transcript. `core/src/transcript.rs` folds a session into `Item`s
(`ItemKind::User`, `Assistant`, `Tool`, `TurnSummary`, `Notice`,
`Compaction`, `RunReport`) and streams `TranscriptOp`s. A reopened thread
shows exactly what streamed live (CNV2).

Slash commands. `core/src/skills.rs` lists the app commands (`/model`,
`/guide`), the session commands (`/compact`, `/auto`, ...), prompt templates
and skills (`/skill:<name>`), and expands them before sending: a skill or
`/guide` becomes a `<skill name=... location=...>` block followed by the
user's text, and `$name` pulls a skill into any message. Both GUIs build
their slash menu from `Update::Commands`.

Run report and Undo (CNV6, CNV7). Eukhe owns both. After a run that did
something Undo cannot take back (a write outside the project, say), the last
row of that turn, after the reply, is a run report naming those steps. Undo
(`undo_turn`) puts the whole project back to the start of the newest prompt
not yet undone, so it also takes back the user's and other threads' changes
since; the turn diff (`turn_diff`) shows exactly that. Undo and Diff are
offered on the newest prompt's turn summary only.

Computer use (`spec/computer-use.md`). Local Studio adds no engine. Eukhe
gives three tools, `computer_windows`, `computer_observe`, `computer_act`. A
session has them only if Eukhe's `computer.enabled` was on when it opened;
`computer.apps` lists the apps they may touch (empty: none); consequential
actions are refused unless allowed. No approval prompts: the bounds are
settings, the safety is seeing and stopping. The core reports, per thread,
whether its session was offered the tools (`ComputerAccess`); while a
`computer_observe` or `computer_act` call runs, `ComputerUse::Driving` with
the window and the newest screenshot; the bar naming the thread on the
computer (`Update::ComputerBar`); one `NotificationKind::ComputerInUse` per
run; screenshots as 512-pixel thumbnails whose full PNG `load_tool_image`
returns. The Settings switch (`Update::ComputerSwitch`) sets
`computer.enabled` through the daemon (Eukhe writes `config.cfg`, never
`settings.json`) and applies to threads opened afterwards. Linux drives X11
only. Known fault at Eukhe v0.10.90: Stop during a `type` step can leave a
key down on the X server, which keeps typing; the fix is on Eukhe's branch
fix/x11-release-flush. `computer_smoke` fails on it, rightly (CU5): never
loosen the smoke for it.

## 5. Anneal: what is proven

`decide/` is a dependency-free `no_std` crate holding the run decisions the
core links: `owed`, `becomes` and `reports` over the fieldless enums `Phase`,
`Seen` and `Report`, plus `Run` and `Run::step`. Anneal (google/anneal,
alpha) captures the MIR rustc builds from `decide/src/lib.rs` and checks, in
the Lean kernel, a proof (`decide/proof/Proof.lean`) that it meets
`decide/proof/Spec.lean`.

RUN6 is `runEndsOnce`: `Decided p ∧ ∀ w, Reach p w → Holds p w`.

- `Decided`: `owed`, `becomes` and `reports` give exactly one answer for
  every input, so `Run::step` takes the only one.
- `Holds`, on every world `Reach` builds (every interleaving of a send, a
  busy send, the daemon starting and ending the run, its events, snapshots,
  roster rows, the grace running out, the release): at most one report;
  `Finished` only once the run ended; `NeverStarted` only for a run the
  daemon never starts; once the core saw the end, `Finished` was reported;
  once every push arrived, the end was reported or is still owed; a run that
  never starts is reported once the grace ran out.

Each function is also proven to run without undefined behavior and return.
It trusts: the model `Reach` makes of Eukhe (events in order and at most
once, one run at a time, ...), the routing in `core/src/studio.rs` that
picks the `Seen`, the glue Anneal cannot capture, rustc's MIR, Anneal and the
Lean kernel (`spec/README.md`, What Anneal proves and what it trusts). Four
`Seen` values are outside the model and unproven: `HandedOverRunning`,
`HandedOverIdle`, `RowGone`, `Dropped`.

Profile v1 limits: Anneal captures scalars and fieldless enums passed in,
and refuses a function that returns an enum. So proven functions answer
yes-or-no questions (`becomes(phase, seen, to) -> bool`), and `Run`, its
`impl` and the derives exist only under `cfg(not(anneal))`. The gate rejects
any other `cfg` in `decide/src`, so `core` links exactly what was proven.

Run it (x86-64 Linux only):

```sh
cargo install cargo-anneal --version =0.2.0-alpha.16 --locked
cargo anneal setup
cd decide && cargo anneal verify --request anneal.json
```

It must print `CRATE VERIFIED`. The version is the one `decide/anneal.lock`
pins. That file pins, one per line: `cargo-anneal` (the version), `crate`
(sha256 of the crate it is built from), `archive` (the Lean toolchain archive
it downloads), `capture` (the capture binary the receipt names), `spec`
(`sha256sum decide/proof/Spec.lean`), `request` (`cat decide/anneal.json
decide/Cargo.toml | sha256sum`), and `since` (commits up to it are not
judged).

To change or add a law: the owner confirms it first, as a row of
`spec/README.md` naming the wrong build it rejects. Then change
`decide/src/lib.rs`, `Spec.lean` and `Proof.lean`; run `cargo anneal
verify`; re-pin `spec` (and `request` if `decide/anneal.json` or
`decide/Cargo.toml` changed); and edit the RUN6 row, all in one commit. The
gate's `pin` check rejects a commit that changes `Spec.lean`, the request or
a pin without both. Never weaken a law to make a proof pass; a rule Anneal
cannot state about this repo's code lands in Eukhe.

## 6. The gate

`gate.nu` judges trees taken out of git, never the working copy. Install the
hooks once with `nu gate.nu install` (it sets `core.hooksPath` to
`.githooks`).

| Mode | Judges | Runs |
| --- | --- | --- |
| `nu gate.nu fast` | the staged tree (pre-commit) | `pin`, `version`, `comments`, `workflows`, `guide`, `fmt`, `clippy`, `anneal`, `controller-typecheck`; a check with a path pattern only when a changed path matches it |
| `nu gate.nu push` | the tip of each pushed ref (pre-push) | the same, plus `controller-test`, `linux-clippy`, `linux-build`, `macos`, `smokes`, `selftest` |
| `nu gate.nu full` | `HEAD`, every check, comments in every line added since `9997e4c18` | everything, then names what no check runs (`local_smoke`, the GUI smokes and snapshots, `linux/bundle.nu`, `release.nu`, `computer_smoke` off Linux) |
| `nu gate.nu selftest` | planted breaks in a scratch clone | each plant must be rejected by exactly its checks, for its own reason |

- Every check rebuilds from the judged tree (its files touched first, one
  lock on the cargo target, `WAITING` while another run holds it).
- A check that cannot run here prints `SKIPPED` and rejects unless named:
  `LOCAL_STUDIO_GATE_ACCEPT_SKIP=macos,smokes git push`, or `--accept-skip
  macos` by hand. Only `linux-clippy`, `linux-build`, `macos`, `smokes` and
  `anneal` can be skipped. A push that changes `eukhe.sha256` refuses the
  `smokes` skip. `full --runner` accepts only the other OS's checks.
- `smokes` runs `computer_smoke` first on Linux (inside the `linux/` dev shell
  under `xvfb-run` and `dbus-run-session`), then the seven core smokes, each
  on its own scratch dir under the gate dir (`~/.cache/local-studio-gate`);
  after each it stops the daemon, kills what is still on that dir after 20 s,
  and fails if the dir cannot be removed. It needs
  `LOCAL_STUDIO_SMOKE_AGENT`.
- `guide` reads this file: every backticked span with a `/`, no space and no
  placeholder is a repo path that must exist, and `path:name` must name a
  word in that file; every `nu gate.nu <mode>`, `--example <name>` and
  `nu <script>.nu` must exist. Write anything else that has a `/` (a model
  name, a branch) without backticks.
- A check earns its place only by a selftest plant it rejects; the selftest
  refuses to start if a check has none. The plants are in `gate.nu`
  (`plants`): bad formatting, an `unwrap`, a comment in each language, a lock
  on another tag, a flipped hash digit, a weakened `Spec.lean`, a workflow on
  `pull_request_target`, a flipped sidebar order, a wrong screenshot, a
  disabled hook, a guide citing a missing file, and more. A plant whose check
  could not run here is printed `UNPROVEN`; a plant rejected for another
  reason than its own is `MISJUDGED`.
- On the server, `.github/workflows/gate.yml` runs `nu gate.nu full
  --runner` on every push: job `linux-x64`, then `macos-arm64`, on the
  owner's self-hosted runners, one real-model run at a time. Workflows
  trigger only on `push`, set `permissions: {}` and pin actions by commit
  SHA; the `workflows` check holds `gate.yml` to exactly what `gate-flow` in
  `gate.nu` states. Never approve a fork pull request's workflow run.

## 7. The smokes

Every smoke drives the real core and the real Eukhe daemon; all but
`local_smoke` drive the real model (anthropic/claude-haiku-5-5, thinking
low) and end with a usage report that must count real tokens and cost
(`core/examples/support/real_model.rs:check_usage`). Each takes the release
`eukhe` (`<target>/eukhe/<tag>/eukhe` after an app build) and needs
`LOCAL_STUDIO_SMOKE_AGENT=<creds dir>`, e.g.
`cargo run -p local-studio-core --example smoke -- <eukhe> <scratch>`.

| Smoke | Proves |
| --- | --- |
| `core/examples/smoke.rs` | A real tool call, its file, summary and reply (CNV1); reopened equals live (CNV2); steering and edit-from-here (CNV3); run report and Undo (CNV6, CNV7); restarts keep setup (DUR2); commands, skills, templates, `/guide`, images, fan-out |
| `core/examples/workspace_smoke.rs` | Files stay inside the project (WSP1), git truth (WSP2), pull request links (WSP5), Local dashboard numbers (LOC3), usage totals (CNV5), terminals |
| `core/examples/working_smoke.rs` | One start time across a tool step (RUN1); a run ending while the core re-attaches, the supervisor held by `kill -STOP`, finished exactly once (RUN5) |
| `core/examples/durable_smoke.rs` | Quit mid-turn on a real `sleep 8`: the daemon survives, the reopened core shows output and reply, the prompt once (DUR1) |
| `core/examples/order_smoke.rs` | Sidebar order by last user message across restarts and a rename (ORD1, ORD2) |
| `core/examples/stuck_smoke.rs` | Stop within 20 s (RUN2), agreement after a worker `SIGKILL` within 45 s (RUN3), Delete (RUN4) |
| `core/examples/providers_smoke.rs` | Built-in and custom providers end to end, against `core/examples/provider_stub.rs` (PRV1-3, DUR3) |
| `core/examples/computer_smoke.rs` | Computer use on Xvfb with `gtk4-demo` windows: refusal, thumbnails and full images, restart, Stop while typing, the switch (CU2, CU4, CU5, CU8). Linux, inside `nix develop ./linux` |
| `core/examples/local_smoke.rs` | The bundled controller against stub engines: loaded, stale, unreachable, recovered, no model (LOC1, LOC2). No login; port 18091 free; `bun` on `PATH` |

`providers_smoke`, `computer_smoke` and `local_smoke` start sibling binaries,
so build them with `cargo build -p local-studio-core --examples` and run them
from `<target>/debug/examples/` (`local_smoke <eukhe> <scratch> <bind ip>
<host name>`). Stop a scratch daemon with
`cargo run -p local-studio-core --example smoke -- --stop <socket>`. Assert
what a correct app always shows (a tool call and its file, order, real
tokens), never model wording. When a smoke fails a correct build, fix the
check's wrong assumption; never add a retry or a longer timeout.

GUI smokes (real windows, real core): Linux `local-studio --smoke`,
`--smoke-kernel`, `--smoke-providers`, and `--snapshot <dir> [filter]`, which
renders every fixture scene to PNG with no daemon; macOS `LocalStudio
+smoke`, `+smoke-conversation`, `+smoke-shell`, `+smoke-panels`,
`+smoke-providers`, `+smoke-kernel`, `+snapshot <dir>`. The gate runs none
of them: run them by hand after a UI change and look at the PNGs.

## 8. The GUIs

Linux (`linux/AGENTS.md`): its own Cargo workspace, built inside
`nix develop ./linux` (Rust, Zig 0.15 for libghostty-vt, GTK 4.22,
libadwaita 1.9, WebKitGTK, Xvfb, D-Bus). From `linux/`: `cargo build`,
`cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`. The app
runs `$EUKHE_BIN`, else the `eukhe` beside it, else the one on `PATH`.
`linux/bundle.nu` (run from `linux/`) assembles the release layout.
`local-studio --version` prints the version and `local-studio guide` this
page. Colors come from `linux/src/colors.rs`, icons from
`linux/src/icons.rs`, client-only preferences from `linux/src/prefs.rs`.

macOS (`macos/AGENTS.md`): `env -u DEVELOPER_DIR nu macos/build.nu
[--configuration Debug|Release] [--action build|run|smoke|smoke-shell]`
builds the kit, the UniFFI bindings, `swift build` and the `.app`; SwiftLint
strict with zero violations. `StudioStore` routes every `Update` to one
feature store. The Swift for Undo, Diff and the run report has never been
compiled (no Mac): say so when you touch it. The macOS app has no
print-and-exit argument: its `+` arguments drive the running app, so the
guide reaches it through `/guide` only.

## 9. Versions, the Eukhe pin, releases

- One version: `[workspace.package].version` in the root `Cargo.toml`.
  `controller/package.json` must equal it (gate `version`, G10). Set both,
  then `cargo update -w` and `cargo update -w --manifest-path
  linux/Cargo.toml`.
- One Eukhe: both workspaces pin `eukhe-client` and `eukhe-types` to one
  release tag (git dependencies in the root `Cargo.toml`), and both
  `Cargo.lock` files must resolve it to one commit (gate `pin`, G3). The apps
  bundle the `eukhe` of that tag: `eukhe.nu` checks the archive against
  `eukhe.sha256`, unpacks it into `<target>/eukhe/<tag>/` and fails if that
  dir differs in any file, name or mode. It heals nothing: remove what the
  error names. `EUKHE_BIN=<eukhe>` bundles an unverified binary with a
  warning, for development; a release build refuses it.
- Moving the pin: change the tag, relock both workspaces, then write the
  hashes only with `nu -c 'use eukhe.nu; eukhe pin .'`, which records an
  archive only after `gh attestation verify <archive> --repo gildrb/eukhe`
  passes. `eukhe.sha256` changes only in the commit that moves the pin; the
  `pin` check rejects any other change to it.
- `nu release.nu` (on Linux inside `nix develop ./linux`) refuses
  `EUKHE_BIN`, a tree that differs from the commit, a controller version
  that differs, and a `HEAD` not tagged `v<version>` (`--untagged` for a local
  look). It writes the asset `assets.json` names and its `SHA256SUMS` into
  `<repo>/dist/`, then starts the built app and requires it to show the
  version. The Linux asset is self-contained (bundle, Nix closure, a
  bubblewrap launcher); Debian 13 is the only distribution it has run on.
- `.github/workflows/release.yml`, on a tag `v<version>`: `admit` refuses a
  tag not on main or without a passing gate run for each platform of
  `assets.json`; the builds run on the self-hosted runners; `publish`
  re-hashes, attests and drafts the release for a person to publish.

## 10. The controller

`controller/` is a Bun service (`controller/src/main.ts`) on port 18091 that
watches the inference servers on one machine and links machines into a fleet
with a shared key. Check it with `cd controller && bun install && bun run
typecheck && bun run test`. A controller you start for work uses port 18091
and its own data root; never stop one you did not start. More in
`docs/controller.md`.

## 11. Pitfalls learned the hard way

- Isolate every run: `HOME`, `EUKHE_DAEMON_SOCKET`, `EUKHE_CODING_AGENT_DIR`
  and `LOCAL_STUDIO_DATA_DIR` under one scratch dir; stop that daemon after.
  Never touch the user's own daemon socket or its processes.
- Unset every inherited `EUKHE_*` variable before you start a scratch daemon
  (`for v in $(env | grep -o '^EUKHE_[A-Z_]*'); do unset $v; done`): a
  leftover one points the run at real state.
- Never put a scratch dir under the OS temp dir: Eukhe counts it as a
  workspace root, so a write there is no outside step and the run report never
  comes. The smokes give their daemon `TMPDIR=<scratch>/tmp`; the gate puts
  scratch under its own dir.
- Link, never copy, `auth.json`: `ln -s "$(realpath <creds>/auth.json)"
  <scratch>/agent/auth.json`. Eukhe writes refreshed tokens back through the
  link; a copy that refreshes rotates the token and logs the real account
  out. Copy `models.json` and `settings.json` with mode 0600; after the run
  remove only the link. The core examples do this from
  `LOCAL_STUDIO_SMOKE_AGENT`.
- The providers smokes write keys: they need their own `auth.json` holding
  `{}`, never a link (`core/src/scratch.rs:check_scratch_agent` refuses).
- One cargo target for all worktrees (`CARGO_TARGET_DIR`); the gate locks it
  while a check builds.
- In the `linux/` dev shell, `dbus-run-session` needs the shell's own config:
  `dbus-run-session --config-file=$(dirname $(readlink -f $(which
  dbus-daemon)))/../share/dbus-1/session.conf -- <command>`.
- GTK headless: `GDK_BACKEND=x11 GSK_RENDERER=cairo xvfb-run -a -s '-screen 0
  1600x1000x24' <command>`.
- One real-model run at a time, a handful of short prompts.
- A key left typing after Stop during computer use is Eukhe's fault
  (section 4), not the smoke's.
- A session worker can outlive a force-stopped daemon (Eukhe, Unchecked):
  kill only the PIDs your own run started.

## 12. Cheat sheet

```sh
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
nix develop ./linux -c sh -c 'cd linux && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo build'
nu gate.nu
nu gate.nu fast
nu gate.nu full --accept-skip macos
nu gate.nu selftest
cd decide && cargo anneal verify --request anneal.json
cargo run -p local-studio-core --example smoke -- <eukhe> <scratch>
cargo run -p local-studio-core --example smoke -- --stop <socket>
cd controller && bun install && bun run typecheck && bun run test
nu -c 'use eukhe.nu; eukhe pin .'
nu release.nu --untagged
local-studio guide
```
