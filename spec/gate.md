# The gate

Laws, row format and branches: `README.md`. The gate is not a product law. It is the place the product's rows are enforced before a commit or a push. This file states what `gate.nu` on branch `gate` really checks; what the first version of this file planned and the gate does not do is marked PLANNED or listed under Unchecked.

Today the gate is two git hooks on the developer's own machine (`nu gate.nu install` sets `core.hooksPath` to `.githooks`). Nothing on GitHub runs it, so `--no-verify` and a merge in the GitHub UI skip it: it is advisory until G7 exists.

## The gate's three laws

`gate.nu` names three laws of its own, and every check and every selftest plant names the one it serves (`nu gate.nu` prints them). A check earns its place only by rejecting a planted wrong tree: `gate.nu:main selftest` refuses to start if any check in `gate.nu:catalog` has no plant that must be rejected by it.

| Law | Statement in `gate.nu` |
| --- | --- |
| exact | What lands is exactly the tree that was judged. |
| ran | No check counts as passed unless it ran. |
| sound | A change that breaks an `AGENTS.md` rule, a build or a documented end-to-end flow on either OS is rejected. |

## Modes

| Mode | Judges | Runs | When |
| --- | --- | --- | --- |
| `fast` | The staged tree, against `HEAD`. | `pin`, `comments`, `fmt`, `clippy`, `controller-typecheck`; the last three only when a changed path matches the check's own path pattern. | pre-commit |
| `push` | The tree of the tip of each pushed ref, against its merge base with the remote ref or `main`. Commits below the tip are not judged one by one. | `fast`, and `controller-test`, `linux-clippy`, `linux-build`, `macos`, `smokes`, `selftest`, each only when a changed path matches its pattern. | pre-push |
| `full` | `HEAD`, with every check regardless of what changed. | Everything, then prints what no check runs yet: `local_smoke`, the GUI smokes and `linux/bundle.nu`. | By hand, before a release |

## Rows

Each row is one of the gate's laws, or one part of `sound`. The plants are the entries of `gate.nu:plants`; the selftest drives the real hooks over each in a scratch clone and fails on a plant that survives, on one rejected by any other set of checks than the one it names, and on a sound change that is rejected.

| Id | The gate guarantees that | Gate law | Check | The wrong tree it rejects (plant) |
| --- | --- | --- | --- | --- |
| G2 | The gate judges the tree that will land, not the files on disk: the staged tree at commit, the pushed commit's tree at push. | exact | `gate.nu:materialize` checks the tree out of git into the gate's own directory and fails unless `git write-tree` there gives back the same tree id; `gate.nu:main fast` passes it the index, `gate.nu:main push` each pushed tip. | A staged break with the fix left unstaged (`staged-broken-worktree-fixed`); a pushed commit that is broken while the branch checked out is fixed (`pushed-broken-head-fixed`). The two mirror plants (`staged-clean-worktree-broken`, `pushed-clean-head-broken`) must pass. |
| G6 | A check that did not run is not a pass, and a gate that was weakened does not judge itself. A check that cannot run here prints `SKIPPED` and rejects the push unless the user names it with `--accept-skip`, which takes only `linux-clippy`, `linux-build`, `macos` and `smokes` and prints that the tree was not checked by it. A push that changes `gate.nu` or `.githooks/` runs the selftest of the pushed tree. | ran | `gate.nu:judge` (a skip is a rejection), `gate.nu:accepted` (the closed list), `gate.nu:check-selftest` (runs the pushed tree's own `selftest`). | A push with the smokes skipped and not accepted (`skip-not-accepted`); a `gate.nu` whose `check-fmt` returns pass without running (`weakened-check`); a pre-commit hook that exits 0 first (`disabled-hook`). `skip-accepted` must pass. |
| G1 | Both workspaces and the controller build and lint clean: the type-level rows hold (`README.md` GUI1, and `unwrap_used`, `expect_used` and `unsafe_code` denied in both `Cargo.toml` files). | sound | `gate.nu:check-clippy` (`cargo clippy --workspace --all-targets --locked -- -D warnings`), `gate.nu:check-linux` (clippy and a full build of `linux/` inside its dev shell), `gate.nu:check-controller` (typecheck, and `bun run test` on push), `gate.nu:check-macos` (`macos/build.nu` and SwiftLint, on a Mac only). `gate.nu:check-fmt` and `gate.nu:check-comments` run beside them; they enforce `AGENTS.md` rules and no row of this spec. | An `.unwrap()` in core (`unwrap-in-core`); a core signature change the GTK app does not follow (`core-breaks-gtk`); a GTK call that does not exist (`gtk-missing-method`); an error only a full build finds (`linux-fails-only-when-built`); a TypeScript type error (`type-error-typescript`); a wrong controller status code (`controller-wrong-status`); a Swift type error (`type-error-swift`, never run: no Mac). `sound-change-everywhere` and `comment-shaped-text` must pass. |
| G3 | The Eukhe the code is built against is one release: `Cargo.toml` pins every Eukhe crate to one tag, both `Cargo.lock` files resolve that tag to the same commit, and an `EUKHE_BIN` handed to the smokes reports that version. | sound | `gate.nu:check-pin`; the first lines of `gate.nu:check-smokes` for `EUKHE_BIN`. | The tag changed in the manifest only, in one lock only, or one lock moved to another commit (`pin-manifest-only`, `pin-root-lock-only`, `pin-linux-lock-only`, `pin-one-lock-other-commit`); an `EUKHE_BIN` that prints another version (`unpinned-eukhe-bin`). |
| G5 | The core smokes pass on the judged tree, on the real model and the real Eukhe daemon, each on its own scratch dir with its daemon stopped afterwards: `smoke`, `workspace_smoke`, `working_smoke`, `durable_smoke`, `order_smoke`, `stuck_smoke`, `providers_smoke`, one at a time. They run on a push that changes `core/`, `controller/`, a root `Cargo` file, `rust-toolchain.toml` or `eukhe.nu`, and in `full`. | sound | `gate.nu:check-smokes`. It skips, and so rejects unless accepted, when `LOCAL_STUDIO_SMOKE_AGENT` is not set. | The sort keys compared the other way round in `core/src/threads.rs` (`sidebar-order-flipped`, must be rejected by `order_smoke`). That is the only plant aimed at a smoke, and it has not been run: see State. |

### Planned

| Id | The gate would guarantee that | Check (PLANNED) | The wrong tree only it rejects | Waits for |
| --- | --- | --- | --- | --- |
| G4 | The spec points at real checks: every `file:function` cited in `spec/` exists, and a row not marked PLANNED cites one. | A parse of the tables in `spec/*.md` against the tree. | A smoke function renamed or deleted while its row still claims it; a new row with an empty check. | `spec/` and the code on one branch. Today `spec/` is on `spec-first` only and each row's code on another branch, so no single tree holds both. |
| G7 | The gate cannot be skipped: `main` and the release workflow accept only a commit the gate passed on both the Mac and the Linux runner. | `.github/workflows/gate.yml`, run on `push` by the owner's self-hosted runners, never on a fork's pull request, required by a ruleset on `main`. `release.md` REL6 already reads it and fixes its shape: a successful `push` run for the exact commit with one passing job named after each key of `assets.json` (`linux-x64`, `macos-arm64`). A run with an accepted skip must not produce a passing job. | A commit pushed with `--no-verify`; a merge through the GitHub UI; a tag on an ungated commit. | The owner's runners, a Mac, an Eukhe login on each runner, and the workflow itself, which is on no branch. |

## State

- One full selftest run is recorded for the tip of `gate` (`cae2f9cd4`), on Linux with no Eukhe login: 22 plants rejected by exactly their checks, 5 sound changes accepted, none survived, none blocked, 2 not run. The 2 are `sidebar-order-flipped` and `type-error-swift`, and the run printed `UNPROVEN in this run: smokes macos`. It was not repeated for this file.
- So G5 is unproven: the only evidence that `check-smokes` rejects anything is `unpinned-eukhe-bin`, which fails before a smoke starts. No recorded gate run has run a smoke.
- `check-macos` has never run.
- The gate was built on `main` and has not run on any other branch of `README.md`. Three known gaps follow from that and are under Unchecked: `eukhe.sha256`, `computer_smoke`, and the spec itself.

## Unchecked

- The gate is advisory until G7: `git commit --no-verify`, `git push --no-verify` and a GitHub merge skip it, and a machine that never ran `nu gate.nu install` has no hooks.
- `eukhe.sha256` (`release.md` REL3). `gate.nu:check-pin` reads `Cargo.toml` and the two locks and nothing else. Once the gate runs on a tree that has `eukhe.sha256`, `check-smokes` fetches Eukhe through `eukhe.nu:binary` and that re-hashes the cache, but only when the smokes run, and a pin bump that forgets `eukhe.sha256` and touches no smoke path would pass `fast`. PLANNED: `check-pin` calls `eukhe.nu:pins`. Not built; waits for `gate` and `eukhe-hash` on one branch.
- Smokes the gate does not run: `local_smoke`, `computer_smoke` (`computer-use.md` CU2), the GTK `--smoke` (`README.md` GUI2 and the click half of CNV7), the macOS smokes, and `linux/bundle.nu`. `full` prints the ones it knows about; `computer_smoke` is not in that list either. Every row whose only check is one of these is enforced by a person running it.
- A plant for each smoke. Only `order_smoke` has one. PLANNED, none built: mark a thread stopped on Stop without the daemon confirming (`stuck_smoke`, RUN2); shut the daemon down when the core shuts down (`durable_smoke`, DUR1); drop the project-root check from file reads (`workspace_smoke`, WSP1); write the key into `models.json` (`providers_smoke`, PRV3); keep an engine "loaded" after it stops answering (`local_smoke`, LOC1); ignore the call id when loading a tool image (`computer_smoke`, CU2); let Undo run without the confirmation (GTK `--smoke`, CNV7). Until a smoke has a plant, a smoke whose assertion was loosened until it always passes is not caught.
- A push judges only the tip of each ref. A broken commit under a fixed tip lands unjudged.
- The former row G8 is retired: `core/src/scratch.rs:check_scratch_agent` refuses to start a key-saving smoke on a linked, shared or real agent dir, and `providers_smoke.rs:main` and `linux/src/main.rs:main` call it, but no check fails a tree with either call removed. PLANNED: a plant that removes the call and must be rejected. macOS has its own copy of the refusal, `macos/Sources/App/ProvidersSmoke.swift:refusal`.
- `providers_smoke.rs:built_in` links the real `auth.json` before `check_scratch_agent` guards the custom-endpoint half.
- A wildcard arm would hide an unrouted `Update` from G1; `clippy::wildcard_enum_match_arm` is not enabled, and no plant adds an `Update` variant routed in neither GUI.
- The author of a check is so far the only author of its plants. Someone who has not read `gate.nu` proposing breaking patches before a release is a practice, not a check.

## Open owner decisions

Listed, not decided.

- G7: when the self-hosted runners and `gate.yml` come, and whether its job names stay the ones `release.yml` already expects.
- Whether a gate run with `--accept-skip` may ever count for a release. Today a Linux machine can push only by accepting the `macos` skip, and a machine with no login by accepting `smokes`.
- Whether the gate's `sound` law should name the product laws (L1, L2, L4, L5) instead of "an `AGENTS.md` rule, a build or a documented end-to-end flow": `check-comments` and `check-fmt` serve no row of this spec.
- Whether `push` should judge every pushed commit or, as built, only each tip.
- Which of the planned plants are worth their run time: each smoke plant costs a real-model run of several minutes.
- Whether G4 is wanted once the spec and the code share a branch.
