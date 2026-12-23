# Local Studio for designers

This page is for people who work on look and feel: UI designers, front-end designers,
illustrators who script their tools, and anyone who wants an agent to see a screen.
It covers what Local Studio can show the agent, what the agent can show you, and how
to stay in control. When something does not work, see [Troubleshooting](troubleshooting.md).

Shortcuts are written the macOS way. On Linux, `Cmd` is `Ctrl` and `Option` is `Alt`.
Every shortcut can be changed in Settings › Keybindings.

Platform marks used below:

- **Linux**: the GTK app (`linux/`). Built and checked by the smokes.
- **macOS**: the SwiftUI app (`macos/`). Some parts are not built or checked yet; they
  are marked.

## 1. What Local Studio is, in one paragraph

Local Studio is a desktop window onto Eukhe, an agent engine that runs as a separate
background process (the Eukhe daemon). A *thread* is one conversation with an agent in a
*project* folder. Threads keep running when you close the window, and the Eukhe terminal
app sees the same threads. You do not need to write code to use it: a project can be a
folder of mockups, exported assets, or notes.

## 2. Show the agent what you see

### Images in prompts

- Attach image files to a prompt from the composer's attach button (Attach Files).
- Images you send, and screenshots tools produce, show as thumbnails in the timeline.
  Click a thumbnail to open it full size.
- After an app restart, older images show `Image not loaded · Load`. Click Load to fetch
  that one image again. This keeps long threads fast to open.

Whether the model can read the image depends on the model you picked. Pick a model with
image input in the model picker (`Cmd+Shift+M`).

### SnapShots

A SnapShot captures a window into the composer, so you can ask "what is wrong with this
layout?" without saving a file first.

- Shortcut: `Cmd+Option+Shift+S` (Linux: `Ctrl+Alt+Shift+S`).
- Settings: Linux, Settings › Appearance › SnapShots; macOS, Settings › SnapShots.
- Options on Linux: Enable SnapShots, Include conversation text, Play a sound, Flash the
  window.

On Linux the settings page describes the capture as "this window", meaning the Local
Studio window. To show the agent another app, use computer use (section 4).

## 3. The browser panel

The right panel (`Cmd+Option+B`) has a Browser surface for previewing pages, for example
a local dev server at `http://localhost:5173` or a static HTML mockup.

| Action | Shortcut |
| --- | --- |
| Open the browser preview | `Cmd+Shift+J` |
| Focus the address field | `Cmd+L` (while the preview has focus) |
| Reload | `Cmd+R` |
| Zoom in / out / reset | `Cmd+=` / `Cmd+-` / `Cmd+0` |
| Next / previous panel tab | `Ctrl+Cmd+Right` / `Ctrl+Cmd+Left` (Linux: `Ctrl+Super+Right` / `Ctrl+Super+Left`) |

- Linux uses WebKitGTK; macOS uses WKWebView.
- The browser is **yours**, not the agent's. The agent cannot click or read it. If you want
  the agent to look at a page, take a SnapShot, attach a screenshot, turn on browser use
  (below), or let it use computer use on a browser window.

### Browser use: the agent's own browser (Linux)

Settings › General › **Browser use for new threads** gives threads opened afterwards a
headless Chromium of their own, with a fresh profile each time. The agent can open a page,
for example your dev server at `http://localhost:5173`, and read it. You do not see that
browser; you see its steps as tool cards in the timeline.

- It needs Chromium or Google Chrome installed, `bun`, and the browser server installed in a
  source checkout of Local Studio. If something is missing the switch is greyed out and says
  what. The Linux release download does not include the server.
- The agent can open any address, including ones on your own network.
- The macOS app has no switch yet.

Other panel surfaces useful for design work:

- **Files**: a read-only view of the project folder. It cannot leave the project.
- **Diff**: what changed in the project (stacked or split layout).
- **Device**: iOS simulators (through `xcrun simctl`, so macOS only) and Android emulators
  or devices (through `adb`). Use it to look at a mobile build next to the thread.
- **Terminal**: a real terminal in the project folder.

## 4. Computer use: let the agent drive a design app

With computer use, the agent can list windows, take screenshots of them and send mouse
and keyboard input. The tools are Eukhe's: `computer_windows`, `computer_observe` and
`computer_act`. Typical uses: "open the export dialog in this app and export at 2x",
"compare these two windows", "check the spacing in this screen".

### Turning it on

1. Settings › General › **Computer use for new threads**. Turn it on.
2. List the apps the agent may touch. There is no app list in the Local Studio UI. Add
   them to `computer.apps` in Eukhe's global `settings.json` (in the Eukhe agent folder).
   An app not on the list is refused by Eukhe, and no image of it is shown or saved.
3. Start a **new** thread. The switch applies to threads opened after the change; a thread
   that was already open keeps what it had. Turning the switch off stops an open thread
   from using it: its next screenshot is refused.

### What you see while it runs

- A computer bar names the window in use and shows the newest screenshot of the thread
  you are looking at, with a **Stop** button.
- Each screenshot shows as a thumbnail on its tool card in the timeline.
- Each run raises one system notification once a computer step works (or has run 5 s),
  so you know the agent is on your screen even when the window is hidden.
- If two threads use the computer, each shows only its own screenshots.

### Stopping

Press Stop in the bar, in the notification, or the composer's Stop button. Stop takes the
thread off the computer within 20 seconds. Do not type in a window the agent is typing in.

There are **no approval prompts** before each click. Safety comes from three things: the
allowed app list, seeing every step, and Stop. A run that changed things outside the
project ends with a run report row that lists those steps.

### Platform limits

- **Linux**: the only tested setup is X11 (the check runs under Xvfb). Eukhe drives the
  desktop through X; Local Studio cannot yet tell you in Settings that a Wayland-only
  session has no X server (planned). The daemon keeps the `DISPLAY` it started with, so a
  daemon started from a tty or over ssh may refuse.
- **macOS**: needs Screen Recording, Accessibility and Input Monitoring permissions, given
  in System Settings › Privacy & Security. The in-app permission screen is planned, not
  built. The macOS computer use path is not compiled or checked yet: treat it as
  unverified.

## 5. Themes, typography and the look of the app

- **Appearance**: `Cmd+Option+Shift+A` cycles System → Light → Dark → System. On Linux
  this also drops a chosen theme. Choose a theme with `Cmd+Option+A`.
- **Themes**: the built-in theme is `gildrb`. On both platforms you can import a VS Code
  color theme (JSON) and edit themes in the Theme Editor (`Cmd+Option+Shift+T`).
- **Typography**: Settings › Appearance › Typography sets the interface font and other
  text settings.
- **Interface**: options such as Glass opacity for the composer surface.
- Terminal font, scrollback and cursor blink are in the terminal settings.

## 6. Non-coding workflows

Some patterns that work without writing code yourself:

- **Asset folder as project.** Add the folder (Linux: sidebar folder+ button › Add Folder;
  macOS: File › Add Project). Ask the agent to rename, resize or convert files. Check the
  result in Files and Diff.
- **Try things, then Undo.** The newest prompt's summary row offers **Diff** and **Undo**.
  Undo asks first, then puts the *whole* project back to where it was when that prompt
  started. That includes your own edits and other threads' changes made since, so look
  at Diff first. Undo is refused while a run is going. `Cmd+Z` outside text fields does
  the same.
- **Compare models.** Compare Models (fan out) sends one prompt to several models, each in
  its own thread, so you can compare copy, critiques or image readings side by side.
- **Find old feedback.** The sidebar search matches thread titles, project names and
  message text, also inside words and with small typos.
- **Watch cost.** The Usage page (`Cmd+U`) shows cost, tokens and limits for 24 h, 7 d,
  30 d and 90 d.
- **Keyboard only.** `Cmd+K` opens the command palette; `F6` / `Shift+F6` move focus
  between sidebar, timeline, composer, panel and terminal; `Cmd+L` focuses the composer.

## 7. Permissions and safety

- The agent is **not sandboxed**. It acts with your user account, in your files, with the
  tools Eukhe gives it.
- Undo only restores the project folder. Steps outside it are listed in the run report but
  are not undone.
- Computer use reaches only apps in `computer.apps`, and only in threads opened while the
  switch is on.
- Threads keep running after you close the window. Stop them first if you do not want
  that.

## 8. Not built yet

- Browser use on macOS (on Linux it is new: section 3).
- Other agents over ACP (Claude Code, Codex).
- Windows.
- macOS: the in-app computer use permission screen; the macOS computer use path is
  unverified.

New in both apps: **Distill Skill…** (Settings › Providers, on a model row) lets a larger model
write a skill and label a smaller model Capable or Not capable for it, based on Eukhe's own
judging. **Optimize…** (Settings › Local and the Local page, on a loaded local engine) starts a
thread that measures inference speed without restarting the engine. The macOS code for both has
not been built on a Mac yet. Neither matters for most design work; see the
[Reference](reference.md#new-features).
