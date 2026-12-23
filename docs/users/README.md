# Local Studio user guide

Local Studio is a native desktop app for running many coding-agent threads at once,
on cloud models and on your own local models. It runs on Linux (GTK4 + libadwaita)
and macOS (SwiftUI/AppKit). The agent itself is [Eukhe](https://github.com/gildrb/eukhe):
Local Studio starts the Eukhe daemon, and every thread is an Eukhe session. A thread keeps
running in the daemon after you close the window, and the Eukhe TUI sees the same sessions.

The source and the releases are at
[github.com/Students-of-Local/local-studio](https://github.com/Students-of-Local/local-studio).

## Start here

- [Getting started](getting-started.md): download and verify a release or build from source,
  first launch, first project and thread, providers and the Local fleet.
- [Reference](reference.md): every feature, every settings page and every shortcut.
- [Recipes](recipes.md): short how-tos for common tasks.
- [Troubleshooting](troubleshooting.md): what you see, why, and what to do.
- [Your phone](phone.md): pair a phone, reach this machine over Tailscale or your own Cloudflare
  Tunnel, and run Local Studio on a server.
- [Glossary](glossary.md): the words these pages use.

## Guides by audience

- [Coders](coders.md): worktrees, git and pull requests, terminals, Diff and Undo, project scripts,
  browser use, Skill Distill and the Inference Optimizer.
- [Students and professors](students-professors.md): one project per course, cheap or local
  models, watching cost, finding past answers.
- [Researchers](researchers.md): the Local fleet, custom endpoints, comparing models, usage figures,
  the Inference Optimizer and Skill Distill.
- [Designers](designers.md): the Browser preview, browser use, SnapShots, images, computer use,
  themes.

## Not built yet

These are not in the app today: other agent harnesses over ACP (Claude Code, Codex), Windows,
applying the Inference Optimizer's result (Tune / Apply), and browser use on macOS.
Skill Distill, the Inference Optimizer and browser use are new: see
[Reference](reference.md#new-features).

## Safety in one paragraph

The agent is not sandboxed. It runs commands as you, in your project and outside it.
What protects you: you see every step in the timeline, Stop ends a run within 20 s,
Undo puts the whole project back to the start of the newest prompt, and a run report
lists any step that touched files outside the project. Computer use, when you turn it on,
sees and drives the apps you allow, with no approval prompts. Browser use, when you turn it on
(Linux), lets the agent open any web address, local ones included.
