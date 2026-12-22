# Browser use

Laws, row format and branches: `README.md`. This area file allows PLANNED rows: a PLANNED row
enforces nothing until its check lands, and its code may not land before that check does.

Local Studio adds no browser engine and no browser tool. Eukhe (v0.10.103, MIT) runs the MCP
servers listed under `mcpServers` in the agent `settings.json`, and the model calls them through
its `dyn` tool (`mcp/<server>/<tool>`) or its Python REPL (`await mcp.call_tool`); an MCP call not
marked read-only is an irreversible effect, listed in the run report. The browser is Microsoft's
`@playwright/mcp` (Apache-2.0), pinned to one version in `browser/package.json` with its hashes
in `browser/bun.lock`, started headless with an in-memory profile on a Chromium or Google Chrome
already on the machine; Playwright downloads no browser. `--snapshot-mode none` keeps the server
from writing a page snapshot file into the project after every action: the model reads a page
with `browser_snapshot`, which answers inline.

`Studio::set_browser_use` runs the bundled `eukhe` binary: `eukhe mcp add browser --force -- <bun>
<cli.js> --headless --isolated --snapshot-mode none --executable-path <browser>` to turn it on, `eukhe mcp remove
browser` to turn it off, so Eukhe stays the only writer of `settings.json`. The core reads that
file to report the state (`BrowserUse`): on, off, or why it cannot be turned on (no browser, no
`bun`, the server not installed, no bundled `eukhe`). The browser is found once when the core
starts: `StudioConfig::browser_executable`, else the first of `chromium`, `chromium-browser`,
`google-chrome` on `PATH`. The Linux app passes `LOCAL_STUDIO_BROWSER` as `browser_executable`
and shows the switch in Settings › General › Browser use, off and greyed with the reason
(`browser_use_reason`) while it cannot be turned on; macOS sets none and shows no switch.

## Rows

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| BR1 | With browser use on, a thread opened afterwards can open and read a web page; with it off, a new thread has no browser and no page is fetched. | L5 | `browser_smoke.rs:switched_on`: after the switch, the scratch `settings.json` must differ from before only in `mcpServers.browser`, the core must report `BrowserUse::On`, the new thread's session must list the `browser` connection, and after one real turn asking it to read a page on a stub server on 127.0.0.1 the stub must log a request for it whose user agent names Chrome and a tool output must hold the page's random token, and the project must hold no page snapshot file (`.playwright-mcp/*.yml`). `browser_smoke.rs:switched_off`: `settings.json` must be as before, the core must report `BrowserUse::Off`, a new thread's session must list no `browser` connection, and after a turn asking for the same page the stub must log no request. Fails a build that keeps the browser after the switch goes off, or fetches with it off. It asserts on the stub's log and the tool output, never on model wording. |

## Unchecked

- L5: `browser_smoke` passed on Linux on eukhe-v0.10.103 with Chromium 159 (2026-12-22), and no
  gate check runs it (it is not in `gate.nu`'s `SMOKES`; `nu gate.nu full` names it under what no
  check runs). In two of four runs the first browser calls of the fresh scratch `HOME` failed
  with `TimeoutError` after about 30 s and the model's retry succeeded; the smoke's prompt asks for
  one retry, and the two later runs had no timeout. It is not a cold Chromium: started by hand over
  stdio in a fresh `HOME` with the same arguments, the server answered `browser_navigate` in under
  0.5 s and a navigate and snapshot sent together in under 2 s. The `TimeoutError` is the text of
  Eukhe's failed `dyn` call; what it waits for in the daemon was not found, so a user's first
  browser call may fail the same way.
- L4: `browser/node_modules` is installed by `bun install` from `browser/bun.lock` (sha512 per
  package), but nothing re-hashes it when the core starts the server, and the browser it starts is
  the machine's own, verified by nothing here.
- L1: the GUI switches. Linux routes `Update::BrowserUse` to its Settings row
  (`linux/src/settings.rs`); no GUI smoke drives it. macOS ignores the update and has no switch.
- L5: what the browser may reach. The server runs with the daemon's environment and network; it
  may open any address the model asks for, private and loopback addresses included.
- The app bundles. Neither `linux/bundle.nu` nor the macOS build ships `browser/`: the core looks
  for `browser/node_modules/@playwright/mcp/cli.js` only beside the checkout it was built from
  (`core/src/browser.rs:SERVER_SCRIPT`, resolved from `CARGO_MANIFEST_DIR`), so the released Linux
  asset and the macOS app report `NoServer` and the switch stays greyed. Neither ships a browser
  either: the Linux asset's Nix closure holds WebKitGTK, not Chromium, and the launcher's
  namespace sees the machine's `PATH` and files, so a Chromium installed as a plain binary would
  be found but one from Snap or Flatpak (Ubuntu's `chromium`) was never tried.
  `LOCAL_STUDIO_BROWSER` is read by nothing but the Linux app and checked by nothing.
