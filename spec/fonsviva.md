# Fonsviva

Laws, row format and branches: `README.md`. This area file allows PLANNED rows. Every row below is PLANNED: no code of it exists yet, and none may land before its check does.

Fonsviva (`Students-of-Local/Fonsviva`, MIT) is a separate app: a daemon, `fonsviva serve`, that manages local models on a machine, serves them through an OpenAI-compatible API, and, as an org server, runs an "org brain" (an agent loop whose tools run as server code under each member's role). Local Studio adds no part of it. It attaches to a Fonsviva daemon that runs on the machine, shows what that daemon reports, and lets the user shut it down. The org brain reaches a thread only as tools the org server itself serves.

## What Fonsviva gives

Read at commit `6af7eae2296db5d1609b14d7ac425a4ab4bb0fc6` (2026-11-27). Fonsviva's `SUPPORTED.md` lists nothing as supported yet, and its `docs/API.md` says it was written for the single-user design and is being revised. Fonsviva has published no release.

| Fact | Where |
| --- | --- |
| The daemon listens on `127.0.0.1:7341` (7342 for dev); `FONSVIVA_PORT` overrides it, `0` picks a free port; `FONSVIVA_HOME` overrides the data dir. | `docs/API.md`, Discovery and ownership |
| One daemon owns a data dir and writes `daemon.json` (0600) with `pid`, `port`, `channel`, `data_dir_id` and a per-start `secret`. A client attaches only if `GET /health?challenge=<nonce>` answers the same `data_dir_id` and `proof` = HMAC-SHA256(`secret`, nonce). | `docs/API.md`, Discovery and ownership |
| Local Studio reads `<data dir>/control.token` (0600): scope `control` covers read, pull, run, stop and wiring, never a cloud start, a pod terminate or app keys other than plugin keys. | `docs/API.md`, Auth |
| A plugin key (`POST /api/v1/plugin-keys`) never reaches a cloud model: `/v1/models` lists only local models for it, and a request naming a cloud model gets `cloud_blocked`. | `docs/API.md`, Auth |
| `GET /api/v1/running` lists loaded models (engine, port, context, GPU layers, pid, memory); `GET /api/v1/stats` their measured speed; `GET /api/v1/events` streams changes. | `docs/API.md`, routes |
| `POST /api/v1/shutdown` stops the daemon and every engine it started; open event streams end when shutdown starts. At this commit only the `owner` token may call it: `control` gets 403 `scope` (seen in a run of a debug build). `fonsviva stop --daemon` calls it. | `crates/fonsviva/src/auth.rs:allowed`, `crates/fonsviva/src/server.rs:shutdown_route`, `crates/fonsviva/src/cli.rs:stop` |
| The org brain's agent loop runs on the org server; its tools (search, artifacts, memory, compute requests) are server code that checks the member's role on every call, so the model sees only what the member is cleared for. | `docs/ARCHITECTURE.md`, Org brain; `docs/DECISIONS.md` |
| `read_page` opens only a URL met in the same send (in a `web_search` result or written by the member), and refuses private, loopback and reserved addresses after resolving the name once. | `docs/ARCHITECTURE.md`, Org brain |
| An html artifact is served with a CSP sandbox, and the panel that shows it must frame it with its own `sandbox` without `allow-top-navigation` or `allow-same-origin`. | `docs/ARCHITECTURE.md`, Org brain |
| Extensions may add MCP tools in both directions; nothing of that interface is built. | `docs/ARCHITECTURE.md`, Extensions |

## Rows

| Id | A user can check that | Law | Check (PLANNED) | A wrong build that must fail it | Waits for |
| --- | --- | --- | --- | --- | --- |
| FV1 | When a Fonsviva daemon runs on the machine, the Local page shows it with the models it has loaded and their measured speed, as its own API reports them; a process on its port that fails the `/health` challenge is shown as not verified and is never sent a token. | L1 | `fonsviva_smoke <fonsviva> <scratch>` (new boundary: the Fonsviva HTTP API): starts the `fonsviva` it is handed with `FONSVIVA_HOME` and `FONSVIVA_PORT=0` under the scratch dir, requires the core's snapshot to show it attached with what `/api/v1/running` answers; then a stub that copies the public `data_dir_id` on another port must be shown not verified and must receive no `Authorization` header. Type: the core holds a control token only inside a `Verified` attachment state. | Attaching on `data_dir_id` alone; sending the control token before the proof; showing models from a cache the daemon no longer reports. | A |
| FV2 | Shut down on the Local page, after the user confirms, stops the attached Fonsviva daemon and every engine it started within 20 s through `control.token` (never `owner.token`), and quitting Local Studio never stops it. | L5 | `fonsviva_smoke`: `POST /api/v1/shutdown` with the control token on the verified daemon, then within 20 s `/health` no longer answers, the process the smoke started has exited and the page shows Fonsviva not running; a second core started and quit leaves a fresh daemon answering. Type: `shutdown` takes only a `Verified` attachment, which holds the control token and no other. | Sending the shutdown to an unverified process; reading `owner.token`; stopping the daemon when the core quits; showing it stopped while `/health` still answers. | D |
| FV3 | Local Studio starts a `fonsviva` binary only from a release archive whose sha256 is committed in this repo; with none, it only attaches to a daemon the user started. | L4 | Type: the only constructor of the start command takes a path that came out of the hash check (as `eukhe.nu` does for Eukhe); gate `pin` check over a committed `fonsviva.sha256`. | Starting a `fonsviva` found on `PATH`; starting the standalone app's binary unverified. | B |
| FV4 | A thread can use the org brain's tools (org search, artifacts, memory, compute requests) as MCP tools the org server serves under the member's role, through a plugin key that never reaches a cloud model. | L5 | `fonsviva_smoke`, an org-server stage: a real turn calls one org tool and the server's audit names the member; a request through the plugin key naming a cloud model is answered `cloud_blocked`. | Giving the model the control token; reaching a cloud model through the plugin key. | C |

Waits for:

- A: nothing outside this repo; `fonsviva_smoke` builds `fonsviva` from the pinned commit for the smoke, as the smokes take an `eukhe` path. It is checked by hand until the gate runs it.
- B: a published Fonsviva release with archives to pin.
- C: Fonsviva's extension interface serving MCP tools (Fonsviva `docs/ARCHITECTURE.md`, Extensions), which is not built.
- D: A, and Fonsviva letting the `control` scope shut the daemon down (a change to `crates/fonsviva/src/auth.rs:allowed`, its test and `docs/API.md`, proposed upstream).

## Ideas taken from the org brain, not rows

These land where they belong, not here:

- Eukhe: a page-reading tool that opens only a URL the user wrote or a search of the same turn returned, and refuses private addresses after one resolution. It answers prompt injection that steers the agent to send thread text to an address of the page's choosing. A rule every frontend needs lands in Eukhe (`AGENTS.md`).
- Both GUIs: an html reply or artifact shown in the browser panel is framed with `sandbox` and never `allow-same-origin` or `allow-top-navigation`, opened only when the user asks.

## Open owner decisions

- Fonsviva's `docs/DECISIONS.md` (2026-11-17) says Local Studio bundles `fonsviva` as a built-in plugin and starts the newest installed copy of its channel. Starting an installed copy breaks L4 here, and bundling needs a release to pin (FV3). Until then FV1 and FV2 attach only.
- Fonsviva's `docs/API.md` is being revised for the org server; FV1 and FV2 read the routes as they stand at the commit above.
