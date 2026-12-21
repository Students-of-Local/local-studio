# Recipes

Short how-tos. Shortcuts use Ctrl on Linux and ⌘ on macOS.

## Try a change safely

1. Pick Worktree in the composer (Ctrl+Shift+X) so the thread gets its own checkout.
2. Send the prompt. Watch the tool cards.
3. Diff (Ctrl+D) to review. Undo on the turn summary if you do not want it.

## Compare two models on one task

Use Compare Models in the composer. Each model gets its own thread. Then open Usage (Ctrl+U)
to compare cost and tokens.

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
image (Linux).

## Let the agent drive an app

1. Add the app to `computer.apps` in Eukhe's `settings.json`.
2. Turn on Settings › General › "Computer use for new threads".
3. Open a new thread. Stop ends the run; the bar shows what it sees.

## Keep a thread for later

Snooze it (1 hour to next week), Pin it, or Settle it when done.
