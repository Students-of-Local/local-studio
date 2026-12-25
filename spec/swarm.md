# Swarms

Laws, row format and branches: `README.md`. This area file allows PLANNED rows: a PLANNED row
enforces nothing until its check lands, and its code may not land before that check does.

Local Studio adds no swarm engine. Eukhe's `workflow` tool runs the agents, stores each run and
reports it (`workflow_activity`, `workflow_cancel`). The core adds the `/swarm` command, one
setting (the worker model) and the run as a type both GUIs draw (`core/src/swarm.rs:SwarmRun`).

## What the user sees

- `/swarm <request>` in a thread: the thread's own model leads. It splits the request into at most
  four parts for the smaller worker model chosen in Settings › General › Swarms. A challenger on the
  worker model reads only the request and argues against the obvious answer. An inspector on the
  lead's model checks every note. The lead then answers: the decision, the objection, what is not
  confirmed, and the test that would settle it.
- The Agents panel opens when a swarm starts (on macOS only if the window has room for it beside the
  thread) and shows its phases, each agent with its model, state and answer, and Stop.
- A request that one call can answer stays one call.
- A worker whose job names no files only reads: Eukhe gives it `read`, `grep`, `glob` and
  `workflow`, no shell and no MCP server, so it cannot search the web. A worker that writes gets
  the files its job names, and no two share one.

The shape comes from `Students-of-Local/Swarm-Concepts` (Legio): the visible objection, no silent
change of model, a separate inspector, and an incomplete run that never decides. The instructions
the lead follows are `core/src/swarm.md`, written to the data folder at each `/swarm`.

## Rows

| Id | A user can check that | Law | Check | A wrong build that must fail it |
| --- | --- | --- | --- | --- |
| SWM1 | `/swarm` starts nothing and says why when no worker model is chosen, when the chosen one is not available, or when no request follows it. | L5 | `swarm_smoke.rs:refusals`: each of the three is refused with its own reason and the thread holds no message. | A build that falls back to another model, or sends the bare command to the model. |
| SWM2 | The Agents panel shows the swarm runs Eukhe has, with each agent's end and the model it ran on; the lead answers after the run ended, and a restarted app shows the same runs. | L1 | `swarm_smoke.rs:finished` compares the app's runs with the daemon's own `workflow_activity`; `swarm_smoke.rs:drive` requires the same runs from a second core. | A build that keeps its own view of a run, or loses it at a restart. |
| SWM3 | Stop ends a running swarm within 20 s, with no agent of it left waiting or working, and the lead does not start it again; Stop on the thread right after it leaves the thread idle, its session worker still running. | L5 | `swarm_smoke.rs:stopped`: the run must show Stopped in time, the daemon must list it as cancelled, and after the lead's answer it must list no further run; `swarm_smoke.rs:stopped_twice` stops the thread at once and requires it idle with no notice that its session worker was ended. | A build whose Stop ends only the lead's turn, lets the report of the stopped run start the lead again and then ends the session worker, or keeps the thread on Working because Eukhe's last row for it still counts that report (`core/src/studio.rs:stop_check`; it depends on timing, so one run may miss it). |

## Unchecked

- No gate check runs `swarm_smoke`; run it by hand after a change here.
- L1: that the lead follows `core/src/swarm.md`: the challenger's prompt holding only the request,
  the inspector getting every note, and an incomplete run deciding nothing. The lead writes the
  script, so this depends on the model.
- L5: that a worker runs on no model but the chosen one. The core hands both names to the lead and
  Eukhe refuses a name it does not know, but nothing stops a lead that writes another known name.
  The panel shows the model each agent really ran on.
- No law: whether a swarm answers better than one call. Compare both on the same cases, all calls
  counted, before relying on one.
- L1: the panel in both GUIs. The scenes `68-swarm-running` and `69-swarm-failed` draw it on Linux,
  `panels-swarm-running` and `panels-swarm-failed` on macOS, and nobody compares the pictures.
- L5: that the panel opens and its Stop works in the running app. On macOS `+smoke-swarm`
  (`macos/Sources/Features/Panels/SwarmSmoke.swift:drive`) checks both, but no gate check runs it;
  it has passed on a hosted Mac with a stand-in model, not yet with a real one. No GTK smoke starts
  a swarm.
- The phone shows a swarm's agents in its agent list, not the run.
