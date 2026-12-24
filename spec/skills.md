# Skills: Skill Distill and Inference Optimizer

Laws, row format and branches: `README.md`. This area file allows PLANNED rows: a PLANNED row
enforces nothing until its check lands, and its code may not land before that check does.

Local Studio adds no skill engine. Eukhe loads skills per session (`skills` in the create config),
seeds acceptance checks (`acceptance`, an `AcceptanceSeed`), lets a judge model decide a `Judge`
check, and reports the verdicts (`get_acceptance`, an `AcceptanceState`). Eukhe bundles the
`skill-creator` skill the teacher uses. The core only starts sessions with those fields, folds the
daemon's verdict into a label and stores it.

## What the user sees

- Skill Distill: on a model (the student), the user names a task and a larger model (the teacher).
  The teacher writes an Eukhe skill and up to three tries; each try runs on the student with the
  skill loaded and a `Judge` check the teacher wrote, judged by the teacher model. The model then
  shows Capable for that skill, or Not capable with the judge's evidence. A refuted try goes back to
  the teacher, at most three rounds.
- Inference Optimizer: on a Loaded endpoint of this machine's controller, the user picks a goal and
  a driver model. A thread on the driver model runs the pinned `inference-optimisation` skill in its
  measure-only mode against that endpoint and reports the best configuration it measured.

## Built

| Id | A user can check that | Law | Check | A wrong build that must fail it |
| --- | --- | --- | --- | --- |
| SKD1 | A model shows Capable for a distilled skill only if, in a session of that model with the skill loaded, every check of that session was Confirmed as Eukhe's `get_acceptance` reports it; otherwise Not capable with the judge's evidence. | L1 | Type: `core/src/distill.rs:Capability` has a private field and is built only by `Capability::judged(&AcceptanceState)` (Capable iff there is a check and every check's verdict is `Confirmed`); `DistillPhase::Capable` holds a `Confirmed`, whose private field only `Capability` sets, and the stored run keeps the tries' `AcceptanceState`s (never a label), so a reload rebuilds the label through `judged`. The end-to-end half, `distill_smoke.rs:judged`, requires a judged phase, evidence on Not capable, `judged_at`, and the label to equal that fold over the daemon's own `get_acceptance` of the last try's session (asked by the smoke, not the core). | A build that labels a model Capable from the student's reply, from the teacher's claim, or with no check judged. |
| SKD2 | The label and the skill survive a core restart, and a thread started afterwards on the student model has the skill loaded. | L2 | `distill_smoke.rs:second_run`, a second `Studio` over the same data dir: same phase and `judged_at`, the skill file byte for byte, and a student thread whose live session lists the skill (`list_skills` of its project). | A build that keeps the label only in memory, or does not add the skill to later sessions. |
| SKD3 | Distill writes only inside `<data dir>/distill/<id>/` and never changes the agent folder's `skills/`; Cancel takes every thread it started off within 20 s. | L5 | `distill_smoke.rs:first_run` (`agent/skills` unchanged byte for byte, the skill inside `<data dir>/distill/<id>/`, no run report in any teacher or student transcript: `distill_smoke.rs:no_report`) and `distill_smoke.rs:cancel`. | A build that installs the skill into `agent/skills`, or whose Cancel leaves a try running. |
| SKD4 | On Linux, Distill Skill… on a model in Settings › Providers asks for a task and a teacher (never the student) and starts nothing until both are given; the Skill Distill list there shows the distill's phase as the core reports it, Cancel ends it within 20 s with no thread working, and Forget removes it from the core and the list. | L1 | GTK `--smoke`, after its keys phase (one short teacher turn on the smoke model, cancelled while it writes; the student is another configured model of the same provider and never runs): `linux/src/smoke.rs:distill_form` (Distill disabled until the task is typed, the smoke model offered as teacher), `linux/src/smoke.rs:distill_running` (the core's distill is Writing with the chosen teacher and its Settings row says so), `linux/src/smoke.rs:distill_cancelled` (within 20 s: `Cancelled` from the core, no thread `Working`, the row says Cancelled and has no Cancel) and `linux/src/smoke.rs:distill_forget` (no distill left in `Update::Distills`, the list shows no row). | A Linux build that routes `Update::Distills` to nothing, starts a distill without a task, keeps a cancelled distill running, or whose Forget leaves the distill in the core. |
| SKD5 | A distill whose thread is deleted while it runs ends as Failed within 20 s; it never stays Writing or Trying with no thread working. | L1 | `distill_smoke.rs:delete_teacher`: the teacher thread is deleted while it writes. | A build that advances a distill only on a run's end event, which a deleted thread never sends. |
| OPT2 | Optimize on a Loaded endpoint of this machine starts a thread on the chosen driver model whose session has the pinned skill loaded and whose first prompt names that endpoint's address and model as the controller reports them. | L1 | `optimize_smoke.rs:started`: the thread is on the driver model, the one `config.json` and the first user message name the stub's address and model, and the live session lists a skill under the pinned skill dir. | A build that points the skill at another endpoint or starts it without the skill. |
| OPT3 | Optimize starts and stops no engine, and Stop takes its thread off within 20 s. | L5 | `optimize_smoke.rs:stopped` (Stop within 20 s, the stub engine still answers) and `optimize_smoke.rs:run` (the controller's job ids, from `/api/snapshot`, equal before and after). | A build whose brief lets the skill launch or stop a server. |
| OPT1 | The app bundles and runs only the `inference-optimisation` skill whose every file, name and mode matches `skills.sha256` for the pinned commit of `sybil-solutions/inference-optimisation-skill`. | L4 | `skill-pins.nu:verify`, called through `skill-pins.nu:copy` by `macos/build.nu` (the gate's `macos` check) and `linux/bundle.nu` (no gate check runs it); the gate's `pin` check reads `skills.sha256` and rejects a commit that changes it and leaves its commit line (selftest plant `skill-hash-changed`). The core offers Optimize only with the copy the app found in its bundle (`linux/src/core.rs:optimizer_skill`, `macos/Sources/App/AppDelegate.swift:bundledOptimizerSkill`). | A build that bundles a skill tree differing in one byte, name or mode, or a commit that edits a hash in `skills.sha256` without moving the pin. |

`distill_smoke` and `optimize_smoke` must pass before these rows land; if one fails, its rows go back to PLANNED.

Each smoke covers a new boundary, and no gate check runs either (neither is in `gate.nu` `SMOKES`; `nu gate.nu full` names both):

- `distill_smoke`: Eukhe's acceptance checks and judge model over the daemon protocol (`acceptance` in the create config, `get_acceptance`).
- `optimize_smoke`: the bundled controller (port 18091) and a skill run against a live endpoint, a stub engine the controller reports Loaded.

## PLANNED

| Id | A user can check that | Law | Check (PLANNED) | A wrong build that must fail it | Waits for |
| --- | --- | --- | --- | --- | --- |
| OPT5 | Tune mode: an Apply button relaunches the engine through the controller with the proposed args. | L5 | A recipe launch check that runs without a GPU. | A build whose Apply relaunches with args other than the proposed ones, or with a forbidden arg. | That check. |

## Guard (outside the laws)

The controller's refusal of engine args that force eager, disable CUDA graphs or cap output is under Outside the laws in `README.md`.

## Unchecked

No check enforces these; none has a row.

- L1: how a distill or an optimizer run ends when its thread is restarted, loses its session worker, or finishes while the app is disconnected. The core settles it as soon as the thread has no run left (`core/src/studio/skill_runs.rs:settle_skill_runs`, after every command and event while connected): a failed run as Failed, any other from what the run left (the teacher's files, the student's acceptance checks, the optimizer's best configuration). `distill_smoke.rs` only deletes the thread (SKD5).
- Skill Distill on macOS (the Distill Skill… sheet, the Skill Distill list, Cancel and Forget): no macOS smoke drives it.
- Where the Optimize… button (on a Local endpoint row and the Local page header) sits in each GUI, and the Optimize dialog: no GUI smoke drives either, because none runs a controller with a Loaded engine.
- Optimize… shown disabled with its reason, which the core decides (`core/src/optimize.rs:optimizer_availability`: `NotBundled`, `RemoteEngine`, `NotLoaded`); no check asserts that a GUI draws it.
- The Optimization result (`Update::Optimization`: `Measured` with the best configuration it found, `NoResult` when the run wrote none, or `Failed`) as a GUI shows it.
- L4: `StudioConfig.optimizer_skill` itself takes any skill folder with no hash check; only the apps' bundle step verifies (OPT1), and `optimize_smoke` hands the core an unverified folder.
- Linux keeps the optimizer runs it started in memory only: after a restart the Local rows no longer show their result, and the thread stays in the sidebar.
- A Linux build run from `target/` (not through `linux/bundle.nu`) and a macOS build without `macos/build.nu` carry no skill, so Optimize… shows `NotBundled` there.
