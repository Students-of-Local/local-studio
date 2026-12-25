# Local Studio guide

What an agent needs to work on Local Studio. `local-studio guide` (Linux) prints it; `/guide`
in a thread gives its agent this file (`/guide <text>` adds your text after it). The core
compiles it in (`core/src/lib.rs:GUIDE`). It is a map, not the law: the rules are `AGENTS.md`,
`linux/AGENTS.md`, `macos/AGENTS.md`; what must be true is `spec/README.md` and the area files
beside it. When they disagree with this page, they win: fix this page in the same change.

## 1. What it is

Native desktop clients for coding agents on local and cloud models. Eukhe is the engine, as
libghostty is Ghostty's: sessions, storage, tools, memory, inference, undo, computer use. Local
Studio adds native windows, an inbox across projects and a local-LLM fleet, and reimplements
none of Eukhe. A change Eukhe needs lands in the eukhe repo and arrives by moving the pin (§8).

```
 macos/ (Swift) --UniFFI--> kit/        linux/ (Rust, GTK4 + libadwaita) --crate--
                              \        /
              core/ (local-studio-core: every decision) -- decide/ (proven, Anneal)
                                  |      core/search (local-studio-search: the index)
        eukhe-client, versioned eukhe.daemon protocol, Unix socket
                                  |
        eukhe --mode daemon (supervisor + one worker per session; outlives the app)
```

- `core/src/daemon.rs` starts the daemon through `eukhe-client`'s `ProcessLauncher` on Eukhe's
  socket (`$EUKHE_DAEMON_SOCKET`, else Eukhe's default). An engine crash never takes a window
  down, a turn survives the app quitting, and every Eukhe frontend can attach to a session.
- A GUI only draws. `Studio` methods are fire-and-forget; the core queues `Update`s and calls
  `Waker.wake()`; the GUI drains `Studio.tick()` on its main thread (`linux/src/core.rs`,
  `macos/Sources/Features/Studio/Core.swift`). Answers carry the request id the GUI chose.
- Other harnesses (Claude Code, Codex) are to connect over ACP through one client in `core/`,
  each a launch command for its adapter. Not built yet (Unchecked). Never write per-harness
  drivers or parse a CLI's own output.
- `controller/`: the local-LLM controller (Bun, port 18091; `docs/controller.md`). Check it
  with `cd controller && bun install && bun run typecheck && bun run test`.

Where things are: `core/src/studio.rs` (`Studio`, threads, daemon events, run routing),
`core/src/model.rs` (every type a GUI sees), `core/src/transcript.rs` (session events to items),
`core/src/threads.rs` (sidebar order), `core/src/skills.rs` (slash commands),
`core/src/autocomplete.rs`, `core/src/search.rs` with `core/search/src/lib.rs`,
`core/src/workspace/` (git, jj, files, terminals, providers, settings, usage, Local page),
`core/examples/` (smokes), `decide/src/lib.rs`, `spec/`, `gate.nu`, `eukhe.nu`, `release.nu`.

## 2. The laws and the spec

The owner keeps a few laws, each true of the whole product, instead of many small ones:

- L1 Truth: what the app shows of a session, repository or engine is what Eukhe, git or that
  engine reports, within a stated bound; every decision is made once, in `core/`.
- L2 Durability: no user work is lost when a GUI or the core dies, quits or restarts.
- L4 Provenance: every byte the app downloads or runs is checked against a committed hash.
- L5 Control: neither the agent nor the app reaches beyond what the user allowed, and the user
  can always stop it within 20 s.

L3 and L6 were folded into L1 and L5; ids are never reused. A row is `<AREA><n>`, one sentence
a user can check, its law and the check a wrong build fails: a type (GUI1: `Update` is matched
with no wildcard in `linux/src/app.rs:apply_one` and no `default` in
`macos/Sources/Features/Studio/StudioStore.swift:apply`), a lint (`unwrap_used`, `expect_used`,
`unsafe_code` denied in both `Cargo.toml`), a smoke step, a proof
(`decide/proof/Spec.lean:runEndsOnce`) or a gate rule (`gate.nu:check-version`). Never: a row no
wrong build fails, a law or check weakened to pass, behavior in a row without a check (it goes
under Unchecked), code for a PLANNED row before its check. Read Status, Unchecked and Open owner
decisions in `spec/README.md` before you claim a law holds.

## 3. How to change behavior

1. Edit the row first (`spec/README.md` or `spec/computer-use.md`, `spec/release.md`,
   `spec/gate.md`): sentence, law, check. New behavior gets a row or goes under Unchecked.
2. Make the wrong state unrepresentable: enums, `Result`, no wildcard arms, no two booleans that
   can disagree (`core/src/model.rs:ComputerAccess`, `decide/src/lib.rs:Phase`).
3. Decide in `core/`; a GUI draws `Update`s. A new variant must be drawn by both GUIs.
4. No unit tests, no test scripts, no code comments (the gate rejects added comments in `.rs`,
   `.swift`, `.ts`, `.mjs`, `.nu`, `.lean`). Laws are proven only with Anneal; a new smoke only
   for a new boundary (process, protocol, file format), else extend a smoke function.
5. Least maintenance: reuse Eukhe, ACP adapters, existing crates; copy no project's code in.
   One change per commit, landed with `nu gate.nu land`.
6. Build the real binaries and use the app. Commit with a one-line message (pre-commit runs
   `nu gate.nu fast`).
7. A change users can see also updates the user pages in `docs/users/` (start at
   `docs/users/README.md`) in the same change.

Never stop a process you did not start, write the owner's private models into the repo, alter
controller inference (passthrough; never force eager, disable CUDA graphs or cap output on vLLM
or SGLang), or touch real user state in a check (§10).

Rust, for every line you write or touch:

- Borrow by default (`&str`, `&[T]`, `&Path`); take ownership only to store. Fix a borrow error
  by restructuring (`mem::take`, `Option::take`, `entry()`), never by `.clone()`; clone only an
  `Arc` handle (`Arc::clone(&x)`), a `Copy` value or data that must outlive its source.
- `Arc<str>`, not `Arc<String>`; no `Box` by habit; collect once, `with_capacity` when known;
  build output in one buffer with `write!`.
- Parse strings once at the edge into enums (serde `rename_all`/`tag`, `FromStr`); never compare
  a kind with `== "literal"`. Typed serde over `serde_json::Value`.
- No bare `unwrap` or `expect`; error enums with `From`; newtypes; private by default; small
  types `Copy`, by value.

## 4. The core in practice

`core/src/studio.rs:StudioConfig` names the socket, session dir, data dir, daemon launch and the
bundled controller. `Studio` calls include `start_thread`, `start_threads` (fan-out), `send`,
`abort`, `delete_thread`, `edit_from_here`, `fork_thread`, `undo_turn`, `turn_diff`,
`search_threads`, `suggest`, `accept_suggestion`, `set_computer_use`, `load_tool_image`,
`shutdown`; workspace calls are in `core/src/workspace/api.rs`.

- Threads: one per Eukhe session. The Active list is ordered by last user message, nothing else
  reorders it (ORD1, ORD2). The core follows live events while attached, roster rows otherwise.
- Run state: `decide/src/lib.rs:Run` decides Working, Finished and NeverStarted from what
  `core/src/studio.rs` saw (`decide/src/lib.rs:Seen`), with the start grace
  `core/src/studio.rs:START_GRACE` (30 s). Stop is `abort`; a run not ended after
  `core/src/studio.rs:STOP_GRACE` (5 s) gets its worker stopped (RUN2, within 20 s).
- Transcript: `core/src/model.rs:ItemKind` (User, Assistant, Tool, TurnSummary, Notice,
  Compaction, RunReport). A reopened thread equals what streamed live (CNV2).
- Slash commands: `core/src/skills.rs:AppCommand` (`/guide`), session commands,
  templates and `/skill:<name>`, expanded before sending into a `<skill ...>` block.
- Run report and Undo are Eukhe's (CNV6, CNV7). A run that did something Undo cannot take back
  ends its turn with a report row naming those steps. Undo restores the whole project to the
  start of the newest prompt not yet undone, others' changes included; Diff shows exactly that.
- Thread worktrees (WSP6): git makes one and owns its branch
  (`core/src/workspace/git.rs:create_worktree`), then `core/src/workspace/jj.rs:adopt` gives it a
  private jj repository. Never share one between threads: a `jj undo` in one then moves the user's
  own main. `core/src/workspace/git.rs:settle` puts git and jj on one commit before each status
  read, commit, push and pull, and at each prompt: whichever moved, the other follows. So
  anything that restores an earlier jj operation there, Eukhe included, moves the branch too. A jj
  commit without a description is uncommitted work to git (`core/src/workspace/jj.rs:uncommitted`),
  so `eukhe workspace add` and `merge` there never move the branch.
  Where jj cannot work the worktree is a plain git one; never make a jj failure block git.
- Computer use (`spec/computer-use.md`): Eukhe's `computer_windows`, `computer_observe`,
  `computer_act`, offered to a session only if `computer.enabled` was on when it opened, on the
  apps `computer.apps` lists. No approval prompts; the safety is seeing and stopping. The core
  reports `ComputerAccess` per thread, `ComputerUse::Driving` with window and newest screenshot,
  `Update::ComputerBar`, one `ComputerInUse` notification per run, 512-pixel thumbnails whose
  full PNG `load_tool_image` returns. The switch writes `config.cfg` through the daemon.
- Skill Distill and Inference Optimizer (`spec/skills.md`): `core/src/distill.rs` (a teacher
  model writes a skill and tries; a student session runs each try with the skill loaded and an
  Eukhe `Judge` check; `Capability::judged` folds `get_acceptance` into the label; files under
  `<data dir>/distill/<id>/`) and `core/src/optimize.rs` (the `inference-optimisation` skill
  folder `StudioConfig.optimizer_skill` names; the apps pass the copy `skill-pins.nu:copy`
  checked against `skills.sha256` when bundling (OPT1); measure only, on a
  Loaded engine of this machine; `core/src/optimize.rs:optimizer_availability` gives Ready,
  NotBundled, RemoteEngine or NotLoaded). The glue is `core/src/studio/skill_runs.rs`. macOS
  draws them in `macos/Sources/Features/Pages/Settings/DistillSettings.swift` and
  `macos/Sources/Features/Pages/Local/OptimizeControls.swift`, Linux in `linux/src/skills.rs`;
  the GTK `--smoke` drives Distill, Cancel and Forget (`linux/src/smoke.rs:distill`).
- Browser use (`spec/browser.md` BR1): `core/src/browser.rs` adds the `browser/` package (a
  pinned `@playwright/mcp`) to Eukhe with `eukhe mcp add` (`Studio::set_browser_use`); the core
  reports `Update::BrowserUse`. Linux has the switch in Settings › General; macOS has none.
- Swarms (`spec/swarm.md` SWM1 to SWM3): `/swarm <request>` sends the thread's model the request
  and the path of `core/src/swarm.md`, which tells it to run Eukhe's `workflow` tool with workers
  on the model of Settings › General › Swarms. `core/src/studio.rs:swarm_brief` refuses it without
  that model. The core reads Eukhe's runs every 2 s while one runs and reports `Update::Swarms`
  (`core/src/swarm.rs:SwarmRun`); `Studio::cancel_swarm` stops one. Linux draws them in
  `linux/src/swarm.rs`, macOS in `macos/Sources/Features/Panels/SwarmViews.swift`.
- Local Studio Search (`spec/lss.md` LSS1): `core/src/lss.rs` downloads the pinned `lss` release,
  checks it and adds its MCP server to Eukhe (`Studio::set_lss_use`); the core reports
  `Update::LssUse`. `core/src/mcp.rs:Servers` adds and removes servers for it and for browser
  use. Linux has the switch in Settings › General; macOS has none.
- Updates (`spec/updates.md` UPD1, UPD2): `core/src/updates.rs` looks for a newer release, checks
  who signed it and swaps the app folder (`Studio::install_update`); the core reports
  `Update::Release`. Linux draws it in `linux/src/updates.rs`; macOS does not update itself.
- Remote access (`spec/remote.md` REM1 to REM10): `core/src/remote.rs` listens on port 18092 for
  paired phones while the user has it on; `core/src/remote/session.rs` is one phone's session,
  `core/src/remote/view.rs` what it is sent. `core/src/mailbox.rs:Mailbox` gives the GUI and each
  phone its own queue and open thread. The crate `remote/` holds the wire types, the encrypted
  link and the phone's side (`remote/src/phone.rs:Phone`), which the Litter app links. `host/` is
  Local Studio without a window. A new `Update` must say in both places whether a phone sees it.

## 5. Autocomplete and thread search

Autocomplete (AC1 to AC3). `core/src/autocomplete.rs:Engine` learns word n-grams from prompts
the user sends, once per send, and keeps them in `autocomplete.json` in the data dir
(`core/src/autocomplete.rs:ENTRIES` bound, halved until it fits). `suggest` answers composer
text with `Update::Suggestion`; both GUIs paint the ghost only through
`core/src/autocomplete.rs:ghost_text`, Tab accepts (`accept_suggestion`), typing past a ghost
halves that word's weight. AC1: a ghost shows only for the exact text it was computed for. AC2:
learned once per send, kept across restarts; a broken file is reported and replaced, a newer one
left alone with autocomplete off. AC3: with the setting off nothing is suggested or learned;
slash commands, code, pastes and code-shaped tokens never are. All three are checked by
`core/examples/smoke.rs` (`core/examples/smoke.rs:learned_only_typed_prose`) and the GTK smoke.
No Anneal law: AC4 was withdrawn because it restated two function bodies and its wrong builds
were unreachable. The candidate is an L5 law over every prompt string (nothing sent while off,
no command, code or paste reaches the file); it needs `scan`, `prose` and `typed_like` moved
into `decide/` and an Anneal that states strings, and waits as an Open owner decision.

Thread search (SRCH1 to SRCH3). The index is its own crate, `core/search` (package
`local-studio-search`, typos scored with `neo_frizbee`), built at `opt-level = 3` in every profile
in both `Cargo.toml` files, so the debug smoke times shipped code: keep those lines. The core
keeps it current from Eukhe's saved-session list at connect, each prompt as it is sent
(`core/src/studio.rs:note_sent`) and each run it watched end, and answers on its own thread
(`core/src/search.rs:serve`). SRCH1: with 5 000 threads every query is answered within 16 ms,
inside words and with typos, ranked, and a rename, delete or send shows in the next answer.
SRCH2: only the newest query is answered: `core/src/mailbox.rs:Mailbox` numbers each ask and
`core/src/mailbox.rs:answer_search` queues an answer only if it is the newest asked; the GUIs
draw what they get. SRCH3: the list is searchable within 10 s of start, and a thread deleted
during the first index build is not found. `core/examples/search_smoke.rs` checks all three on
5 000 saved sessions (`core/examples/search_smoke.rs:SEARCH_BOUND`, `LIST_BOUND`), about 4 min;
the gate plants `stale-search-answer` (every answer queued) and `deleted-while-indexing` (a
build landed unchecked against the thread list), each rejected only by that smoke's message.

## 6. Anneal: what is proven

`decide/` is a dependency-free `no_std` crate with the run decisions `core` links:
`decide/src/lib.rs:owed`, `becomes`, `reports` over fieldless enums, plus `Run::step`. Anneal
(alpha) captures rustc's MIR of `decide/src/lib.rs` and checks in Lean that
`decide/proof/Proof.lean` proves `decide/proof/Spec.lean:runEndsOnce`, the law of RUN6:
`Decided` (each function gives exactly one answer per input) and `Holds` on every world `Reach`
builds (every interleaving of sends, the daemon starting and ending the run, events, snapshots,
roster rows, the grace, the release):

1. at most one report; 2. `Finished` only once the run ended; 3. `NeverStarted` only for a run
the daemon never starts; 4. once the core saw the end of a run it knew of, `Finished` was
reported; 5. once every push arrived, the end was reported, or is still owed, or the core never
knew of the run; 6. a snapshot after the grace ran out has reported a run the daemon never
starts as never started.

It trusts the model of Eukhe in `Reach`, the routing in `core/src/studio.rs`, rustc, Anneal and
Lean. Four `Seen` values are outside the model (`HandedOverRunning`, `HandedOverIdle`,
`RowGone`, `Dropped`). Anneal captures scalars and fieldless enums and refuses a function that
returns an enum, so proven functions answer yes-or-no; `Run` and its `impl` exist only under
`cfg(not(anneal))`, and the gate rejects any other `cfg` in `decide/src`.

Run it on x86-64 Linux, with the version `decide/anneal.lock` pins:

```sh
cargo install cargo-anneal --version =0.2.0-alpha.16 --locked && cargo anneal setup
cd decide && cargo anneal verify --request anneal.json    # must print CRATE VERIFIED
```

`decide/anneal.lock` pins `cargo-anneal`, `crate`, `archive`, `capture`, `spec` (sha256 of
`Spec.lean`), `request` (`decide/anneal.json` with `decide/Cargo.toml`) and `since`. A new or
changed law is confirmed by the owner first, as a row naming the wrong build it rejects; then
change the code, `Spec.lean` and `Proof.lean`, verify, re-pin and edit RUN6's row in one commit
(`gate.nu:check-pin`). A rule Anneal cannot state about this code lands in Eukhe.

## 7. The gate

`gate.nu` judges trees taken out of git, never the working copy. `nu gate.nu install` once sets
`core.hooksPath` to `.githooks`. Its own laws: exact (what lands is what was judged), ran (no
check passes unless it ran), sound (a change that breaks a rule, a build or a documented flow is
rejected).

- `nu gate.nu fast`, pre-commit, the staged tree: `pin`, `comments`, `guide` always; `version`,
  `workflows`, `fmt`, `clippy`, `anneal`, `controller-typecheck` when a changed path matches. It
  takes no skip: without cargo-anneal a commit that touches `decide/` is rejected.
- `nu gate.nu push`, pre-push, each pushed tip: also `controller-test`, `linux-clippy`,
  `linux-build`, `macos`, `smokes`, `selftest`.
- `nu gate.nu land`: waits for its turn on this machine, fetches, rebases on origin/main, pushes
  that commit to a land/ branch, waits for its gate run on the server and then moves main to it.
  A conflict stops it: resolve it, `git rebase --continue`, land again. A run that did not pass
  stops it too, and land prints why: cancelled, a failed check, or a plant the selftest MISJUDGED.
  Land the same commit again to rerun what did not pass. GitHub refuses any other push to main.
- `nu gate.nu smoke <name>`: a tool, not a judge: one smoke on the working copy (§8).
- `nu gate.nu full`: every check on `HEAD`, comments since `gate.nu:SINCE`; then names what no
  check runs (`gate.nu:unwired`): the core smokes no list there names, the GUI smokes and
  every snapshot scene but one, `linux/bundle.nu`, `release.nu` and the release workflow,
  `computer_smoke` and `update_smoke` off Linux.
- `nu gate.nu selftest [plant ...] [--at <rev>]`: plants each break of `gate.nu:plants` in a
  scratch clone, side by side but for the real-model ones; each must be rejected by exactly its
  checks, for its own reason (else MISJUDGED). A check with no plant stops it; a plant that cannot
  run here prints UNPROVEN. A change to a line a plant replaces changes the plant too, or `cites`
  rejects it (`gate.nu:anchors`).

A check that cannot run prints `SKIPPED` and rejects unless named:
`LOCAL_STUDIO_GATE_ACCEPT_SKIP=smokes git push`, or `--accept-skip` (`gate.nu:SKIPPABLE`).
A push accepts the other OS's builds by itself (`gate.nu:ELSEWHERE`).
A push that changes `eukhe.sha256` refuses the `smokes` skip; `full --runner` accepts only the
other OS's checks (`gate.nu:ELSEWHERE`). `smokes` runs `computer_smoke` first on Linux, then
`gate.nu:SMOKES`, then on Linux `gate.nu:LINUX_SMOKES`, each on its own scratch dir, stopping the
daemon and killing leftovers after.
The gate dir is `~/.cache/local-studio-gate`; give each agent its own with
`gate.nu:LOCAL_STUDIO_GATE_DIR`, since selftest deletes `st` inside it.

`gate.nu:check-guide` holds this page to the tree: a backticked span with a `/` is a path in the
tree, `path:name` must name a word in that file, every gate mode, `--example` and `nu` script
cited must exist, and no line is over 100 columns. So cite identifiers as `path:name`; write a
model name or branch with a `/` without backticks.

On the server, `.github/workflows/gate.yml` (`gate.nu:gate-flow`) runs `nu gate.nu push` on each
land/ branch and each pull request into main from a branch of this repo, and by hand
`nu gate.nu full --runner`, which a release needs on its commit; other pushes start nothing.
Job `linux-x64` first runs `nu gate.nu settings --check`: the repo settings
(`gate.nu:settings-wanted`: rulesets on main and `v*` tags, actions limited to
`gate.nu:ACTIONS`, read-only token, fork approval) must match, and `nu gate.nu settings` sets
them. `macos-arm64` runs while `MACOS_RUNNER` is `true`. Only gate.yml takes pull requests;
other workflows run on push, dispatch or call. Never approve a fork's run.
`nu gate.nu runner install` registers a runner; `nu gate.nu runner check` checks it.

`.github/workflows/mac.yml` lints and builds the Mac app on a GitHub-hosted Mac after a landing
that changes it, and draws every picture. It blocks nothing: a red run means main holds a broken
Mac app. A run with no step done found no free Mac: `gh run rerun <id>`.

## 8. Smokes, GUIs, releases

Smokes drive the real core, the real daemon and (all but `local_smoke`) the real model,
anthropic/claude-haiku-5-5 at thinking low, and end with a usage report of real tokens and cost
(`core/examples/support/real_model.rs:check_usage`). Run one with
`LOCAL_STUDIO_SMOKE_AGENT=<creds dir> nu gate.nu smoke <name> [argument ...]`: it builds the
working copy, runs that example with the pinned `eukhe` on a scratch dir of its own as the gate
does (`gate.nu:run-smoke`), stops its daemon and cleans up. It judges no commit.

- `--example smoke`: tool call, reply, reopen (CNV1-3), run report and Undo (CNV6-7), restarts
  (DUR2), commands, `/guide`, images, fan-out, autocomplete (AC1-3).
- `--example workspace_smoke`: files (WSP1), git (WSP2), worktree history (WSP6), PR links, Local
  numbers, usage.
- `--example working_smoke`: RUN1, RUN5. `--example durable_smoke`: DUR1.
  `--example order_smoke`: ORD1, ORD2. `--example stuck_smoke`: RUN2-4.
  `--example search_smoke`: SRCH1-3. `--example remote_smoke`: REM1-10, a phone and a host in one
  process on a real thread.
- `--example providers_smoke`: PRV1-3. `--example local_smoke`: LOC1-2, no login, port 18091 free
  and `bun`; it takes an address of this machine other than loopback, and its host name.
- `--example distill_smoke`: SKD1-3. `--example optimize_smoke`: OPT2-3, port 18091 free, `bun`.
- `--example browser_smoke`: BR1, `bun` and a Chromium on `PATH`, or its path as the argument.
- `--example swarm_smoke`: SWM1-3. `--example lss_smoke`: LSS1, `bun` and the network.
- `--example update_smoke`: UPD1, UPD2: a real turn runs on while the app folder is replaced by a
  signed release from a stub on 127.0.0.1.
- `--example computer_smoke`: CU2, CU4, CU5, CU8, Linux only. Its Stop step needs Eukhe v0.10.103
  or later, which releases and flushes a key a cancelled `type` step left down.

Stop a scratch daemon: `cargo run -p local-studio-core --example smoke -- --stop <socket>`.
Assert what a correct app always shows, never model wording; when a smoke fails a correct build,
fix the wrong assumption, never add a retry or a longer timeout.

Linux (`linux/AGENTS.md`): own workspace, inside `nix develop ./linux`; from `linux/`:
`cargo build`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`. Arguments:
`--version`, `guide`, `--smoke`, `--smoke-kernel`, `--smoke-providers`, `--snapshot <dir>`
(`linux/src/main.rs:Command`). macOS (`macos/AGENTS.md`):
`env -u DEVELOPER_DIR nu macos/build.nu`, SwiftLint strict; the Swift for Undo, Diff, run report,
autocomplete and search was never compiled here (no Mac): say so when you touch it. The gate
runs no GUI smoke and draws one scene (`gate.nu:check-linux-build`): run the smokes by hand after
a UI change and look at the snapshots.

Versions and the pin. One version in the root `Cargo.toml`; `controller/package.json` equals it
(`gate.nu:check-version`); relock both workspaces after a change. Both workspaces pin
`eukhe-client` and `eukhe-types` to one Eukhe tag; the apps bundle that tag's `eukhe`, checked
by `eukhe.nu` against `eukhe.sha256` into `<target>/eukhe/<tag>/` (it heals nothing: remove what
the error names). `EUKHE_BIN` bundles an unverified binary, for development only. Write the
hashes only with `nu -c 'use eukhe.nu; eukhe pin .'`, in the commit that moves the pin.
The pin moves by itself: the hourly timer `eukhe-update` on the owner's Linux machine runs
`nu eukhe.nu update`, which pushes the newest Eukhe release to main through the push gate. A
refused release fails that unit and stays on the local branch eukhe/refused: fix it from there.
`nu release.nu` builds the asset `assets.json` names into dist/ (`--untagged` for a look). A
release is cut by hand: an administrator runs `gh workflow run release.yml --ref main`, and
`.github/workflows/release.yml` tags `v<version>` on main's tip once the gate's push run there
passed, builds only the platforms whose gate job passed and drafts the release for a person.

## 9. Pitfalls

- Isolate every run: `HOME`, `EUKHE_DAEMON_SOCKET`, `EUKHE_CODING_AGENT_DIR`,
  `LOCAL_STUDIO_DATA_DIR` under one scratch dir; unset every inherited `EUKHE_*` first; stop
  that daemon after; never touch the user's own socket or processes.
- No scratch dir under the OS temp dir: Eukhe counts it as a workspace root, so a write there is
  no outside step. The smokes give their daemon `TMPDIR=<scratch>/tmp`.
- Link, never copy, `auth.json` (`ln -s "$(realpath <creds>/auth.json)" <scratch>/agent/`): a
  copy that refreshes rotates the token and logs the account out. Copy `models.json` and
  `settings.json` mode 0600; remove only the link. The providers smokes need their own
  `auth.json` holding `{}` (`core/src/scratch.rs:check_scratch_agent`).
- One cargo target for all worktrees (`CARGO_TARGET_DIR`); gate builds run one per machine, in
  its `gate` folder, where nothing else may build (`gate.nu:judge`).
- In the `linux/` dev shell: `dbus-run-session --config-file=$(dirname $(readlink -f $(which
  dbus-daemon)))/../share/dbus-1/session.conf`; headless GTK with `GDK_BACKEND=x11
  GSK_RENDERER=cairo xvfb-run -a -s '-screen 0 1600x1000x24'`.
- One real-model run at a time, a few short prompts. A worker can outlive a force-stopped
  daemon (Eukhe, Unchecked): kill only PIDs your run started.

## 10. Cheat sheet

```sh
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
nix develop ./linux    # then, from linux/:
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo build
nu gate.nu fast
nu gate.nu selftest guide-cites-gone guide-cites-renamed
nu gate.nu full --accept-skip macos
cd decide && cargo anneal verify --request anneal.json
nu gate.nu smoke smoke    # any smoke of core/examples, on the working copy
cargo run -p local-studio-core --example smoke -- --stop <socket>
nu eukhe.nu    # the pinned Eukhe and the newest release
systemctl --user start eukhe-update; journalctl --user -u eukhe-update
local-studio guide
```
