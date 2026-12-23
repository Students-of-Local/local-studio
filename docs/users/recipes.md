# Recipes

Short how-tos. Shortcuts use Ctrl on Linux and ⌘ on macOS.

## Try a change safely

1. Pick Worktree in the composer (Ctrl+Shift+X) so the thread gets its own checkout.
2. Send the prompt. Watch the tool cards.
3. Diff (Ctrl+D) to review. Undo on the turn summary if you do not want it.

## Compare two models on one task

Use Compare Models in the composer (Linux: "Compare Models (fan out)" in the composer options;
macOS: "Run on several models" in the model picker). Each model gets its own thread. Then open
Usage (Ctrl+U) to compare cost and tokens.

## Use a model on your own machine

1. Start the engine under the Local controller (Settings › Local), or run your own server.
2. Your own server: Settings › Providers › add a custom endpoint, Test Connection.
3. Pick the model with Ctrl+Shift+M.

## Find an old answer

Type in the sidebar Search field. It matches titles, projects and message text, with typos.
Ctrl+Shift+F searches the project files instead.

## Stop a run that went wrong

Press Stop. Then use Diff and Undo on the newest turn summary. Check the run report, if any:
steps outside the project are not undone.

## Ship a change as a pull request

Use the header split button: Commit, Push, then Create PR. A text model writes the message
and PR text from Settings › Source Control.

## Show the agent a screen

Capture a window with SnapShot (Ctrl+Alt+Shift+S); it goes into the composer. Or attach an
image: the composer's attach button, paste, or drop a file.

## Let the agent drive an app

1. Add the app to `computer.apps` in Eukhe's `settings.json`.
2. Turn on Settings › General › "Computer use for new threads".
3. Open a new thread. Stop ends the run; the bar shows what it sees.

## Keep a thread for later

Snooze it (1 hour to next week), Pin it, or Settle it when done.

## Let the agent read a web page (Linux)

1. Have Chromium or Google Chrome and `bun` installed, and in your source checkout run
   `cd browser && PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 bun install --frozen-lockfile`.
2. Turn on Settings › General › "Browser use for new threads".
3. Open a new thread and ask it to open the page.

## Check whether a small model can do a task

1. Settings › Providers: expand the provider, press Distill Skill… on the model.
2. Type the task, pick a teacher model, press Distill.
3. Watch the Skill Distill list: Capable, or Not capable with the judge's evidence.

## Measure a local engine

1. Load a model on an engine of this machine's controller.
2. Press Optimize… on its row in Settings › Local or on the Local page.
3. Pick a goal and a driver model. When the run ends, Copy Configuration or Open Thread.

## Verify a download

Put the release's `SHA256SUMS` next to the file, run `sha256sum -c --ignore-missing SHA256SUMS`,
then `gh attestation verify <file> --repo Students-of-Local/local-studio`.
