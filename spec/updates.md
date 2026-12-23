# Updates

Laws, row format and branches: `README.md`. Paths are relative to `core/examples/` unless they
start with `core/src/`, `linux/` or `.github/`.

The Linux release replaces itself from inside the app. `core/src/updates.rs` reads
`releases/latest/download/release.json` when the app starts and every 6 hours after that. When it
names a newer version the sidebar shows Update. Nothing is downloaded before the user clicks it.
Only a copy that runs from a release folder looks for updates
(`linux/src/core.rs:release_folder`); a source build shows its version and no button.

- Origin: the release's `release.json` must carry a Sigstore bundle, `release.sigstore.json`,
  whose certificate names `.github/workflows/release.yml` of this repository on `main`
  (`core/src/updates.rs:WORKFLOW`). That name and Sigstore's public root are compiled into the
  app. The download must then match the sha256 that `release.json` gives for it. A hash from the
  same release proves nothing by itself, so it is never read before the signature holds.
- Replacing: the new release is unpacked beside the app folder, on the same disk, and the two
  folders change places in one rename. The app folder is always one whole release, and its path
  never changes.
- Sessions: threads, settings and the Eukhe daemon's sessions live outside the app folder. The
  daemon outlives the app and goes on from the old folder, so a running turn keeps running. The
  old folder is removed when the app connects to a daemon that does not run from it. When the new
  release carries another Eukhe, the window says so and offers Restart Daemon
  (`linux/src/banners.rs:render_daemon`); until then every thread runs on the old one.
- Restart: the app quits with status 75 and the launcher starts the new release. The open thread
  and the unsent text of every thread come back (`linux/src/updates.rs:Resume`). What does not come
  back is an open terminal, what is attached to an unsent message in any thread, a worktree still
  being set up and a message still being sent: with any of them the app asks before it restarts
  (`linux/src/updates.rs:interrupted`).
- Local models: a loaded engine runs in its own container and stays loaded. The Local controller,
  which passes requests on to it, stops with the app and starts again with the new release
  (`linux/src/app.rs:start_core`). A thread working on such a model loses its connection for that
  time, so the app asks first then too. A model still being downloaded stops, and has to be loaded
  again.
- Menu: a release adds Local Studio with its icon to the applications menu when it starts
  (`linux/src/desktop.rs:register`), so the user unpacks the download and opens it once.

## Rows

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| UPD1 | Update installs only a newer release that this repository's release workflow signed on `main`. Anything else is refused, and the app folder stays as it was. | L4 | `update_smoke.rs:real_signature` serves a list that GitHub really attested for Eukhe's release workflow: it must pass the signature check when that workflow is the one named, and be refused under the identity the app ships with. `update_smoke.rs:update_mid_turn` then serves a list signed by a stranger, an old signed list offered as the new version, and a download that differs from its signed list. After each refusal the app folder must hold the running release with nothing left beside it. Fails a build that trusts any valid signature, that reads the hash without the signature, or that installs an older release. |
| UPD2 | An update during a running turn loses nothing: the turn goes on, and the updated app shows it with its answer. | L2 | `update_smoke.rs:update_mid_turn` installs a release while a real `sleep 45` command runs. `update_smoke.rs:drive` then requires the daemon to run on from the old folder, the core started from the new folder to show the command's output, the reply and the prompt once, and the old folder to go only after the daemon was restarted. Fails a build that stops the daemon, that deletes the folder it runs from, or that never deletes it. |

## Unchecked

- L4: law L4 asks for a hash committed in this repository. An app cannot carry the hash of a
  release made after it, so UPD1 checks who built it instead. The owner asked for updates inside
  the app on 2026-12-23; the wording of L4 is his to change.
- L4: a release that `release.yml` signs is trusted whatever it holds. What may start that
  workflow is `release.md` REL6.
- L4: Sigstore's root is the one compiled in from the `sigstore-trust-root` crate, pinned by
  `Cargo.lock`. If Sigstore replaces its keys, an app that never got the newer crate refuses every
  update, and its user downloads the release again by hand.
- L2: the restart itself. The launcher's exit status, the thread and text that come back and the
  question before it are read, not checked: the smoke starts the core, not the GUI.
- Local models across the restart: read, not checked. It needs a machine with a GPU and Docker.
- The menu entry and its icon: read, not checked.
- `update_smoke` is not in `gate.nu`'s `SMOKES`, so no gate check runs it.
- macOS: the app does not update itself. It needs a signed build first (`release.md`).
