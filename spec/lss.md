# Local Studio Search

Laws, row format and branches: `README.md`. This area file allows PLANNED rows: a PLANNED row
enforces nothing until its check lands, and its code may not land before that check does.

Local Studio Search (`lss`) is a separate project, `Students-of-Local/magnus`; Magnus is the name
of its independent form, and inside Local Studio it stays LSS. Local Studio adds no search engine.
It pins release v0.3.0 and hands its compact MCP server (`search` and `read`) to Eukhe, which runs
the servers listed under `mcpServers` in the agent `settings.json`.

- The binary is one of the release's two Linux archives. Its sha256 is committed in
  `core/src/lss.rs` and checked before the archive is unpacked.
- The server is the release's npm package. `lss/bun.lock` holds the sha512 of it and of every
  package it needs, and `bun install --frozen-lockfile` checks them.
- Both go to `<data dir>/lss-0.3.0` the first time the switch is turned on, and are used again
  after that. `core/src/mcp.rs:Servers` runs the bundled `eukhe mcp add lss` and `eukhe mcp remove
  lss`, so Eukhe stays the only writer of `settings.json`.

The Linux app has the switch in Settings › General › Local Studio Search, greyed with the reason
(`core/src/lss.rs:lss_use_reason`) while it cannot be turned on. Moving to a newer release means
changing the version, both hashes, `lss/package.json` and `lss/bun.lock` in one commit.

## Rows

| Id | A user can check that | Law | Check | A wrong build that must fail it |
| --- | --- | --- | --- | --- |
| LSS1 | With search on, a thread opened afterwards can search through Local Studio Search; with it off, a new thread has no such server, and turning it on again downloads nothing. | L5 | `lss_smoke.rs:switched_on`: the scratch `settings.json` may differ only in `mcpServers.lss`, which must name a binary that is there, and one real turn must end with a tool output holding the server's fenced answer. `lss_smoke.rs:switched_off`: `settings.json` as before, a new thread without the connection, and no `Installing` state on the next switch. | A build that edits other settings, leaves the server listed, or downloads at every switch. |

## Unchecked

- L5: no gate check runs `lss_smoke`, so run it by hand: it needs the network, GitHub and
  public search services.
- L4: that a download with another hash is refused. The code is the updater's own
  (`core/src/updates.rs:download`), which `update_smoke` checks with a changed archive; no smoke
  offers LSS one. Nothing hashes the installed files again when the server starts.
- L5: where searches go. Each one sends its words to public services from this machine; the switch
  says so. LSS's private Tor profile is not offered here.
- macOS: the release has no Mac build, so the core reports `NoBuild`, and the Mac app shows no switch.
- Commits on `main` of `magnus` after v0.3.0 are not in the pinned build.
