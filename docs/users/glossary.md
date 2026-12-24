# Glossary

- **Thread**: one conversation with the agent. Each thread is an Eukhe session.
- **Project**: a folder (often a git repo) that threads work in.
- **Eukhe**: the agent engine. Local Studio is its desktop app.
- **Daemon**: the Eukhe process that runs threads. It keeps running after the window closes.
- **Session worker**: the daemon's process for one thread.
- **Turn**: one prompt and everything the agent did for it.
- **Turn summary**: the row ending a turn; the newest one offers Diff and Undo.
- **Run report**: a row listing steps of a run that touched files outside the project.
- **Tool card**: a timeline row for one agent step (read, edit, command, web, agent, computer).
- **Subagent**: an agent a thread starts for part of its work; shown in the Agents panel.
- **Compaction**: Eukhe shortening a long thread's history; a notice marks it.
- **Worktree**: a separate git checkout a thread can work in, with a jj history of its
  own, so threads do not collide.
- **Shelves**: sidebar groups: Active, Pinned, Snoozed, Settled, Archive, Working.
- **Settle**: mark a thread done; it moves to Settled.
- **Compare Models**: send one prompt to several models, one thread each ("Run on several
  models" on macOS).
- **Steer**: a prompt sent during a run that goes into that run instead of waiting.
- **Skill**: instructions the agent loads for a kind of task (`/skill:<name>`).
- **Provider**: where models come from: a built-in service, a custom endpoint, or the fleet.
- **Custom endpoint**: an OpenAI-compatible, OpenAI Responses or Anthropic server you add.
- **Local controller**: the service (port 18091) that runs and watches local engines.
- **Fleet**: the machines and engines the controller manages.
- **Engine**: an inference server such as vLLM or SGLang.
- **Stale / unreachable**: an engine that is slow or silent / that does not answer.
- **Computer use**: Eukhe tools that let the agent see and drive allowed app windows.
- **Browser use**: a headless Chromium the agent can drive to open and read web pages (Linux).
- **Skill Distill**: a teacher model writes a skill; a student model is labeled Capable or Not
  capable for it, as Eukhe's judge decides.
- **Inference Optimizer**: a thread that measures a local engine with the
  `inference-optimisation` skill and reports the best configuration it found.
- **Attestation**: GitHub's record of which workflow built a release file;
  `gh attestation verify` checks it.
- **SnapShot**: a window capture put into the composer.
- **Ghost text**: the grey autocomplete word at the caret; Tab accepts.
- **Data dir**: where Local Studio keeps its state (see [Getting started](getting-started.md)).
- **Agent folder**: Eukhe's folder with sessions, `auth.json`, `models.json`, `settings.json`.
