# Local Studio for students and professors

This guide is for people who use Local Studio to learn, teach, write course projects and give
feedback. It covers the parts of the app that matter most for that work. For every feature, see
the [Reference](reference.md). Short how-tos are in [Recipes](recipes.md), fixes in
[Troubleshooting](troubleshooting.md), and the words used here in the [Glossary](glossary.md).

Shortcuts are written the macOS way. On Linux, Cmd is Ctrl and Option is Alt. All shortcuts can
be changed in Settings > Keybindings.

Marks used here:

- **Linux** or **macOS**: the feature exists only on that platform.
- **Unverified**: the code exists but no check runs it, or it was not tried on that platform.
- **New**: landed recently; checked on Linux, not yet built on a Mac.
- **Not built**: does not exist. Do not look for it.

## 1. What Local Studio is

Local Studio is a desktop app for working with AI agents on your own files. The agent itself is
Eukhe. Eukhe runs as a background daemon on your machine. The app is a window onto it.

What this means for you:

- A thread is one Eukhe session: one conversation with the agent, with its tool steps.
- A thread keeps running after you close the window. Open the app again and it is still there.
- The Eukhe terminal app (`eukhe`) sees the same sessions.
- The agent can read files, edit files and run commands in the project folder. It is **not
  sandboxed**. Read the safety section before you point it at anything important.

Platforms: Linux (GTK) and macOS. There is no Windows version.

## 2. Getting started

1. Download and check the app, or build it ([Getting started](getting-started.md#install)).
   Start it. While you have no project, a welcome dialog (Linux) or sheet (macOS) shows.
2. Add a provider: an API key, a custom endpoint, or a local model (section 4).
3. Add a project: a folder on disk, or clone a repository.
   - Linux: the folder+ button in the sidebar, then Add Folder or Clone Repository.
   - macOS: File > Add Project or File > Clone Repository.
4. Start a thread in that project and type a prompt.

Subscription sign-in (for example a Claude or ChatGPT plan) is not done in the app. Run `eukhe`
in a terminal and use `/login` there.

## 3. Organizing course work

### One project per course or assignment

A project is a folder. A simple layout:

```
~/courses/
  algorithms-2027/        <- one project
  thesis/                 <- one project
  grading-cs101-hw3/      <- one project per grading batch
```

Each thread belongs to one project. The agent works inside that folder. The Files panel is
read-only and only shows files inside the project.

Project settings (Defaults and Scripts) are on the project's menu in the sidebar (Linux) or in
Settings > Project (macOS). A project script can, for example, run the course's test suite or
build a LaTeX file. Run it from the scripts menu in the thread header.

### Threads and the sidebar

There is one sidebar for all projects. Threads are ordered by your last message, not by the
agent's last activity. A thread you have not written to in a while sinks, even if the agent was
busy in it.

Shelves help you keep a semester tidy:

| Shelf    | Use it for                                                            |
| -------- | --------------------------------------------------------------------- |
| Pinned   | The threads you return to: course notes, thesis outline. Reorderable. |
| Snoozed  | Come back later: 1 hour, this evening, tomorrow, next week, custom.   |
| Settled  | Done. Can happen on its own after some inactive days (setting).       |
| Archive  | Out of the way but kept.                                              |

Right-click a thread in the sidebar for Pin, Settle, Snooze, Rename, Archive, Delete and more
(on macOS the Thread menu in the menu bar has a shorter list). On Linux the same menu has Fork
Thread, which copies a conversation so you can try another approach without losing the first;
macOS has no Fork.

You can filter the sidebar by project from the same menu.

### Find a past answer

Use the Search field at the top of the sidebar (Linux: Ctrl+F, or "Search threads" in the
command palette; macOS: View > Focus > Search Threads). It matches:

- thread titles,
- project names,
- the text of the messages,
- parts of words, and words with small typos.

So "dijkstra" finds a thread where you asked about "Dijkstra's algorithm", and "recursoin" still
finds "recursion". It is built to stay fast with thousands of threads.

Inside a project, Cmd+P opens a file by name and Cmd+Shift+F searches file contents.

## 4. Running models cheaply and privately

You choose where your prompts go. That choice decides both cost and privacy.

### Option A: a hosted provider

Settings > Providers holds API keys for built-in providers. A key is stored in Eukhe's
`auth.json`, readable only by your user (mode 0600). Prompts and files the agent reads go to that
provider.

### Option B: a model on your own machine

If you run a local server (llama.cpp, vLLM, SGLang, Ollama or anything with an OpenAI-compatible
API), add it in Settings > Providers as a custom endpoint:

1. Add a custom endpoint. Choose OpenAI-compatible, OpenAI Responses or Anthropic.
2. Enter the base URL, for example `http://127.0.0.1:8080`. The app looks for `/v1` itself.
3. Press Test Connection, then refresh the model list.

Prompts then stay on your machine. Nothing is billed.

What to expect on a laptop: small local models are slower and make more mistakes in multi-step
tool work than large hosted models. They are fine for explaining code, drafting, and short edits.
Keep tasks small and check the Diff.

### Option C: the Local fleet

Settings > Local can start the bundled local-model controller, connect machines (for example a
lab desktop with a GPU over a tailnet), and download models from the registry. The Local page
(Linux: server button at the bottom of the sidebar; macOS: View > Local) shows each machine's
speed, memory, GPUs and the loaded model. It needs `bun` on your `PATH`. Background:
`docs/controller.md`.

A lab can run one GPU machine for a group. Each student connects to it as a custom endpoint.

### Pick the model per thread

The model picker in the composer (Cmd+Shift+M) chooses the model for the next message. Mark
favorites to keep the list short. Thinking effort is Cmd+Shift+E. Lower effort is cheaper and
faster.

### Watch what you spend

The Usage page (Cmd+U; Linux: Usage button at the bottom of the sidebar; macOS: View > Usage)
shows cost, tokens and limits over 24 h, 7 d, 30 d or 90 d. Keys c, t and l switch the view;
Cmd+Shift+1 to 4 switch the period. The numbers are the real token counts and costs that Eukhe
recorded.

Tips to spend less:

- Use `/compact` in a long thread. It summarizes old context so each new message sends less.
- Start a new thread for a new topic instead of continuing a very long one.
- Use a smaller or local model for routine questions.
- The context meter in the composer shows how full the context window is.

## 5. Learning with threads

Ways to use the agent as a tutor rather than an answer machine:

- Ask it to explain a file: mention it with `@` in the composer.
- Ask it to quiz you, or to review your solution without rewriting it.
- Attach a screenshot or a photo of a whiteboard as an image.
- Use Compare Models to ask several models the same question and compare answers (Linux:
  "Compare Models (fan out)" in the composer's options menu; macOS: "Run on several models" in
  the model picker).
- Use Edit from Here on an earlier message to try a different question from that point.

Autocomplete learns words from the prompts you send and offers them as grey ghost text. Tab
accepts. It never learns from slash commands, code, or long pastes. Turn it off in
Settings > General > Autocomplete. Its data is `autocomplete.json` in the app's data folder.
On macOS the ghost text is written but has not been built or checked on a Mac yet.

## 6. Course projects

A typical loop for a programming assignment:

1. Add the assignment folder (or clone the starter repository) as a project.
2. Choose Local or Worktree for the thread (Cmd+Shift+X). A worktree is a separate git checkout,
   so the agent's changes do not touch your main copy until you merge them.
3. Ask for one small change at a time.
4. Open the Diff panel (Cmd+D) and read what changed.
5. Run the tests in the terminal (Cmd+J opens the bottom terminal).
6. Commit from the header's git button. The app can write the commit message for you; the
   style is in Settings > Source Control.

The Browser panel can show a local web page your project serves, for example
`http://localhost:3000` (Cmd+Shift+J). This is a preview for you; the agent does not drive it.

**Linux, new**: Settings > General > "Browser use for new threads" gives threads opened afterwards
a browser of their own (a headless Chromium with a fresh profile), so the agent can open your
local page or an online reference and read it. It needs Chromium or Google Chrome, `bun`, and the
browser server installed from a source checkout; otherwise the switch is greyed out with the
reason. The release download does not include the server, and macOS has no switch.

## 7. Grading and feedback workflows (for professors and TAs)

These are suggestions built from existing features. The app has no grading feature of its own.

### Batch review

1. Put the submissions in one folder, one subfolder per student, and add it as a project.
2. Write the rubric as a file in that folder, for example `rubric.md`.
3. Start one thread per submission. Prompt: "Read `@rubric.md` and `alice/`. Write feedback to
   `alice/feedback.md`. Do not change any other file."
4. Read each `feedback.md` yourself before sending anything.

One thread per submission keeps each conversation short (cheaper) and lets you search later
("alice feedback") from the sidebar search.

Several threads can run at once. Cmd-click or Shift-click rows in the sidebar to mark several,
then act on all of them at once (Linux: the bar that appears in the sidebar; macOS: right-click).

### Privacy of student work

Student work may fall under your institution's privacy rules. If it must not leave your machine
or campus, use a local model or a campus server as a custom endpoint (section 4). With a hosted
provider, every file the agent reads is sent to that provider.

### Checking what the agent did

- The timeline shows every tool step: files read, files edited, commands run.
- The Diff shows the full change since the newest prompt started.
- If a run did anything outside the project folder, it ends with a **run report** row that lists
  those steps. This is your record that something reached beyond the project.

### Academic integrity

Whether and how students may use an agent is your course's decision, not the app's. The app has
no detection or policy feature. What it does give you: every thread keeps its full transcript,
and a student can export or show it. If you allow agent use, you can ask students to submit the
threads they used.

## 8. Safety, Stop and Undo

### The agent is not sandboxed

The agent runs commands as your user. It can, in principle, touch any file you can. Keep
important files backed up and under git. Do not run it in your home folder as a project.

### Stop

The Stop button in the composer ends the run. Stop and Delete take a thread off within 20 s.

### Undo and Diff

The newest prompt's turn summary row offers **Diff** and **Undo**. Undo (or Cmd+Z outside a text
field) works like this:

- It asks first.
- It puts the **whole project** back to how it was when the newest prompt started.
- That includes edits you made by hand since then, and files another thread wrote in the same
  project. The Diff shows exactly what Undo will take back: read it first.
- Steps outside the project (the ones in the run report) cannot be undone. Undo names them.
- It is refused while a run is going. Stop first.
- Pressing it again goes back one more prompt.

This makes it cheap to try an idea: let the agent try, read the Diff, Undo if you don't like it.
Because Undo covers the whole project, avoid running two threads in the same project when you
plan to undo; use a worktree per thread instead.

### Computer use

Computer use lets the agent see and control other app windows. It is off unless you turn it on
in Settings > General > "Computer use for new threads", and it applies only to threads opened
after that. Only apps listed in `computer.apps` in Eukhe's `settings.json` are allowed. A bar
shows the window and newest screenshot, with Stop. There are no approval prompts.

- **Linux**: X11 or XWayland only.
- **macOS**: unverified; the code has not been built, and the in-app permission screen is
  planned.

For coursework you rarely need it. Leave it off unless you have a reason.

## 9. Skill Distill: teach a small local model a course skill (New)

A skill is a folder with a `SKILL.md` file that tells the agent how to do one kind of task.
Skill Distill lets a larger model (the teacher) write a skill for a smaller model (the student),
then test the student on it.

Example: a professor wants a laptop-sized local model to give feedback in the course's format.

Where and how, today: the button is in both apps. On Linux it is checked end to end; on macOS
the code has not been built on a Mac yet.

1. In Settings > Providers, expand the provider and press **Distill Skill…** on the student
   model's row.
2. Describe the task, for example "Give feedback on a CS101 homework using the attached rubric
   format". Pick the teacher model (any other configured model). Press Distill. It stays
   disabled until you type a task.
3. A teacher thread writes the skill and up to 3 test tasks, each with a condition to check.
4. The student model runs each task with the skill loaded. The teacher model judges each result.
5. If a check fails, the evidence goes back to the teacher, which revises the skill
   (at most 3 rounds).
6. The Skill Distill list in Settings > Providers shows how far it got ("The teacher is
   writing the skill · round 1", "The student is trying task 1 of 3 · round 1"), then
   **Capable** only if the teacher confirmed every check. Otherwise it shows **Not capable**
   with the judge's evidence.

Details:

- The threads show in the sidebar under a project named "Skill Distill".
- Files are written only inside the app's data folder, under `distill/<id>/`. Your own agent
  skills folder is never changed.
- After that, every thread you start on the student model has the skill loaded.
- The label and the skill survive an app restart.
- Cancel stops all its threads within 20 s. Forget removes the label and the folder.
- "Larger model" is your choice of teacher. The app does not check sizes.
- Capable means: passed the teacher's own checks once. It is not a general guarantee. Keep
  reading the student's output.

Related, also **new**: an **Optimize…** button on a loaded local engine in Settings > Local and
on the Local page measures how fast your local model runs. It only measures; it does not restart
your model server. If it is greyed out, its tooltip says why. See the
[researchers guide](researchers.md).

## 10. Quick reference

| Task                        | Shortcut or place                                  |
| --------------------------- | -------------------------------------------------- |
| Command palette             | Cmd+K                                              |
| Settings                    | Cmd+,                                              |
| Model picker                | Cmd+Shift+M                                        |
| Thinking effort             | Cmd+Shift+E                                        |
| Local vs Worktree           | Cmd+Shift+X                                        |
| Usage page                  | Cmd+U                                              |
| Diff panel                  | Cmd+D                                              |
| Terminal drawer             | Cmd+J                                              |
| Undo newest prompt          | Cmd+Z (outside text fields)                        |
| Jump to thread 1..9         | Cmd+1..9                                           |
| Pin / Settle thread         | Cmd+Shift+P / Cmd+Shift+S                          |
| Stash the prompt            | Cmd+S                                              |
| Compact a long thread       | `/compact`                                         |
| Use a skill                 | `/skill:<name>`                                    |

## 11. Not built

- Windows.
- Claude Code or Codex as the agent inside the app.
- The agent driving a web browser on macOS (Linux has browser use: section 6).
- Any grading, plagiarism or integrity feature.
