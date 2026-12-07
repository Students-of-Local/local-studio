# The gate

Written before any code. Laws and row format: `README.md`. The gate is not a law. It is the one place the laws are enforced: nothing reaches `main` or a release unless every check in `spec/` ran on that exact tree and passed. Every row is PLANNED except the refusal in G8.

A gate check earns its place only by rejecting a wrong tree that nothing else rejects. Each row names that tree; the self-test (G6) plants it and requires the rejection. A check with no such tree is not added. Rules of `AGENTS.md` that serve no law (no comments, formatting) are not gate rows; `cargo fmt --check` runs with G1 because it is free.

## Modes

One script, `gate.nu`, three modes, each a superset of the one before.

| Mode | Runs | When |
| --- | --- | --- |
| `fast` | G1 and G3, on the staged tree (G2). | pre-commit |
| `push` | `fast`, G4, and the smokes of G5 mapped to the changed paths, on each pushed commit. | pre-push, and the required check on the self-hosted runners |
| `full` | Everything: every smoke of G5, and G6. | before a release, and whenever `gate.nu`, `.githooks/` or `spec/` change |

## Rows

| Id | The gate guarantees that | Serves | Check | The wrong tree only it rejects |
| --- | --- | --- | --- | --- |
| G1 | Every type-level row holds: both workspaces, the kit and the controller build and lint clean on every platform this machine can build. | The rows whose check is a type (GUI1, and the planned types in `computer-use.md` and `release.md`) | `cargo clippy --workspace --all-targets --locked -- -D warnings` for the root and `linux/` workspaces, `bun run typecheck`, the macOS build and lint on a Mac. | A new `Update` variant one GUI does not route; an `.unwrap()` in core (`clippy::unwrap_used`). |
| G2 | The gate judges the tree that will land, not the one on disk. | Every row | pre-commit checks out the index into a scratch dir; pre-push adds a detached scratch worktree for each pushed commit. Both share one cargo target. | A staged break with an unstaged fix beside it; a pushed commit that differs from the checked-out branch. |
| G3 | The Eukhe about to be bundled is the pinned one: the committed `eukhe.sha256` names the tag in `Cargo.toml`, and the cached or bundled binary re-hashes to the hash it holds. | L4 | The file's tag is compared with `Cargo.toml`, and the binary is re-hashed on every run, with no network. | A different `eukhe` left in the cache; `eukhe.sha256` edited by hand or left on the old tag after a pin bump. |
| G4 | The spec points at real checks: every `file:function` cited in `spec/` exists, and a row not marked PLANNED cites one. | Every row | A parse of the tables in `spec/*.md` against the tree. | A smoke function renamed or deleted while its row still claims it; a new row with an empty check. |
| G5 | Every smoke row holds on the real core and the real Eukhe daemon, in isolated state: on the real model for every smoke except `local_smoke`, which runs the bundled controller against stub engines. | The rows whose check is a smoke | The smokes named in `README.md`, one at a time: in `push` those mapped to the changed paths, in `full` all of them. The gate adds no smoke of its own. | The planted breaks below. |
| G6 | No check is trivial: each planted break is rejected, and by the check its row names. | Every row | `nu gate.nu selftest`, the one test script `AGENTS.md` allows: it applies each planted break in a scratch worktree and fails on one that survives, on one rejected by a different check, and on a clean tree that is rejected. | A smoke whose assertion was loosened until it always passes; a gate check switched off. |
| G7 | The gate cannot be skipped: `main` and the release workflow accept only a commit with a passing `push` result from both the Mac and the Linux runner. | Every row | A required check on a `main` ruleset, run by the owner's self-hosted runners on pushes to this repository's own branches only, never on a fork's pull request. | A commit pushed with `--no-verify`; a merge through the GitHub UI; a tag on an ungated commit. |
| G8 | A smoke that saves keys never writes them into the real account: it refuses to start on a linked, shared or real agent dir. The real-model smokes do link the real `auth.json`, by `AGENTS.md` rule, and Eukhe writes refreshed tokens through it; this row is about saved keys only. | L5 | The refusal exists: `core/src/scratch.rs:check_scratch_agent`, called by `providers_smoke.rs:main` and `linux/src/main.rs:main`; macOS has its own copy, `macos/Sources/App/ProvidersSmoke.swift:refusal`. That the call is still there is PLANNED, in G6: the self-test starts the providers smoke on a scratch agent dir whose `auth.json` is a link to a second scratch file and requires the refusal. | The `check_scratch_agent` call removed from `providers_smoke.rs:main` or from `linux/src/main.rs:main`. |

## Planted breaks

Each smoke of G5 needs at least one planted break that only it rejects. The first set, one per smoke and one for G1, each a break a careless change could make:

| Break | Must be rejected by | Row |
| --- | --- | --- |
| Compare the sort keys the other way round in `core/src/threads.rs:arrange`. | `order_smoke` | ORD1 |
| Mark a thread stopped on Stop without the daemon confirming. | `stuck_smoke` | RUN2 |
| Shut the Eukhe daemon down when the core shuts down. | `durable_smoke` | DUR1 |
| Drop the project-root check from file reads. | `workspace_smoke` | WSP1 |
| Write the key into `models.json`. | `providers_smoke` | PRV3 |
| Keep an engine "loaded" after it stops answering. | `local_smoke` | LOC1 |
| Add an `Update` variant and route it in neither GUI. | G1 | GUI1 |

The author of a check may not be the only author of its breaks: before each release someone who has not read `gate.nu` proposes breaking patches, and every one that survives becomes a check or an entry here.

## Unchecked

- Until G7 lands the gate is advisory: `--no-verify` and GitHub merges skip it.
- The gate on a machine with no Mac cannot build Swift, and with no Eukhe login cannot run a smoke. It must say which checks did not run, and G7 must not count such a run as passing.
- G3 does not compare the two `Cargo.lock` files with the tag in `Cargo.toml`: `--locked` in G1 is expected to reject a lock that does not match, as cargo does. That case was not run here.
- `providers_smoke.rs:built_in` links the real `auth.json` before `check_scratch_agent` guards the custom-endpoint half; G8 covers only that second half.
- G1 cannot stop a wildcard arm from hiding an unrouted `Update`; `clippy::wildcard_enum_match_arm` is not enabled.
