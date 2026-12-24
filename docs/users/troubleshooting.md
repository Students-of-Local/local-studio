# Troubleshooting

Each entry: what you see, why, what to do.

## The app does not start (Linux release asset)

- Unprivileged user namespaces are off. The launcher always runs the bundled bubblewrap and
  has no other way in. Turn them on, or build from source ([Getting started](getting-started.md)).
- Ubuntu 24.04+: "Ubuntu does not let Local Studio start its own sandbox yet". Run the `sudo`
  command it prints, once. Run it again only if you move the folder.
- Slow drawing: no GL driver is bundled, so outside NixOS it renders on the CPU.

## `sudo` fails in an agent command or a terminal

Everything the Linux asset starts runs in its namespace, and setuid programs do not work there.
Run the command in a terminal outside the app.

## No models in the picker

Add a provider: Settings › Providers (API key or custom endpoint), or `/login` in the `eukhe`
TUI for a subscription. New models show at once.

## A custom endpoint shows no models

Use Test Connection in Settings › Providers. It reads the endpoint's `/v1` model list. Check
the base URL and the key.

## "Restart Daemon" banner

The daemon on the socket is another Eukhe version than the one the app bundles. Restart
Daemon starts the bundled one. If sessions are running it asks first: restarting stops their
runs, and their threads stay saved and reopen on the new daemon.

## Python kernel banner

Eukhe fetches its Python kernel at first launch. If that failed, press Retry, or use
Settings › General › Diagnostics › Install.

## A thread stays Working

Press Stop. It leaves Working within 20 s, even if its session worker hangs. Delete removes a
running thread the same way.

## Undo did more than I expected

Undo is Eukhe's. It puts the whole project back to the start of the newest prompt not yet
undone, so it also takes back your own edits and other threads' files since then. Diff on the
same row shows exactly what Undo will take back. Undo is refused while a run is going.

## Pull says "with conflicts in ..."

You and upstream changed the same lines. The pull is in your files but not committed. In the named
files, keep what you want between `<<<<<<<` and `>>>>>>>` and remove the markers, or ask the agent
to. Then press Commit. A named file that is empty was deleted on one side: delete it to agree, or
put its text back. "Commit to finish the merge" means nothing conflicts and git makes the merge
commit, because you sign commits or git does not know your name. "would replace files" names files
of yours that no commit holds and that Pull cannot merge: files git ignores, or a changed file that
upstream made a link. Commit them or move them away, then pull again. "Files changed during the pull"
means a file was saved at the very moment Pull replaced it: nothing was pulled and your edit is
there, so pull again. "has diverged" means a checkout where Pull does not merge: merge or rebase
there yourself.

## Commit, Pull or Push names jj

The worktree's jj history is in a state git cannot take, and the message says what to do. To go on
without that history, delete the `.jj` folder in the worktree: files and commits stay.

## A run report appeared

The run touched files outside the project. The report lists those steps; Undo cannot take them
back and names them.

## Computer use does nothing or is refused

- It applies only to threads opened after you turned it on (Settings › General).
- The app must be listed in `computer.apps` in Eukhe's global `settings.json`.
- Linux needs X11 or XWayland. On a pure Wayland session Eukhe refuses the tools, but Settings
  does not warn you yet and the switch still turns on (planned).
- macOS needs Screen Recording, Accessibility and Input Monitoring. The macOS path is not
  verified yet.

## Image shows "Image not loaded · Load"

After a restart screenshots are not loaded until you press Load.

## Autocomplete suggests nothing

- Check Settings › General › Autocomplete.
- It learns only from prompts you sent, never from slash commands, code or long pastes.
- A word you typed past is refused and no longer offered.
- "Autocomplete is off": `autocomplete.json` was written by a newer Local Studio; the app
  leaves it as is. "Autocomplete starts over": the file was unreadable, so learning restarts.

## Local page shows stale or unreachable

Stale means the engine is slow or silent; unreachable means it does not answer. The page also
says when an engine is up with no model loaded. Check the engine and the controller (port 18091,
needs `bun`). See [docs/controller.md](../controller.md).

## Optimize… is greyed out

Its tooltip says why:

- "This build carries no inference-optimisation skill.": the app was built without
  `linux/bundle.nu` (a plain `cargo build`) or without `macos/build.nu`. Build it that way.
- "The optimizer measures only engines on this machine.": the engine belongs to another
  machine's controller.
- "Load a model on this engine first."

It also reads "Optimizing…" and stays disabled while a run on that engine is going.

## Browser use is greyed out (Linux)

The switch in Settings › General says why:

- "No Chromium or Google Chrome was found on PATH.": install one, or set
  `LOCAL_STUDIO_BROWSER` to its path, and restart the app.
- "bun is not installed, so Local Studio cannot start the browser server.": install `bun`.
- "The browser server is not installed: run bun install in its browser folder.": in the source
  checkout the app was built from, run
  `cd browser && PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 bun install --frozen-lockfile`. The release
  download does not ship it, so it always shows this.
- "This Local Studio has no bundled eukhe binary to add the browser server with.": build with
  `linux/bundle.nu`.

macOS has no browser use switch yet.

## The first browser step fails with `TimeoutError`

The first browser calls of a fresh setup sometimes time out after about 30 s. Ask the agent to
try again; later calls work.

## A download does not match its hash

`sha256sum -c` against the release's `SHA256SUMS` failed, or `gh attestation verify` refused the
file. Do not run it. Download it again from the release page; if it still fails, report it.
