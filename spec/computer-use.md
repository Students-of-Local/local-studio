# Computer use

Written before any code. Laws and row format: `README.md`. Every check here is PLANNED: no row is enforced yet, and no code may land for a row before its check does.

Local Studio adds no computer-use engine. Eukhe's three tools do the work inside the session worker; the GUI shows what they did, lets the user set what they may do, and stops them. The owner chose the run report and undo over approval prompts, so nothing here asks before an action: the bounds are the user's settings, and the safety is seeing and stopping.

## What Eukhe gives

Read at tag `eukhe-v0.10.88` (computer use first shipped in `eukhe-v0.10.83`; the pin here is `eukhe-v0.10.73`, so every row waits for the pin bump). Local Studio never restates these: a rule every frontend needs lands in Eukhe.

| Fact | Where |
| --- | --- |
| Three tools: `computer_windows`, `computer_observe`, `computer_act`. | `crates/eukhe-core/src/durable/computer/mod.rs:65-67` |
| A session has the tools only if `computer.enabled` was on when it opened. | `mod.rs:252-255` |
| Settings are global, `persist: false`, never set by a project or an agent: `computer.enabled` (off), `computer.apps` (empty: none, matched by name ignoring ASCII case), `computer.takeover` (`refuse`), `computer.consequential` (empty: every one refused). | `crates/eukhe-core/src/settings/cvar/table.rs:1413-1457` |
| The app list, takeover and consequential settings are read at each call. | `crates/eukhe-core/src/durable/computer/policy.rs:70-79` |
| A step naming a consequential action the settings do not allow refuses the whole batch before any step runs; text on screen never authorizes it. | `policy.rs:34-36`, `policy.rs:97-112` |
| A result is a text block plus the screenshot as a base64 PNG image block, with typed `details`. | `mod.rs:563-584` |
| Each step reports `Confirmed`, `Unverifiable` or `Refused`. | `crates/eukhe-desktop/src/error.rs:37-44` |
| A desktop refusal is typed in `details` (`NotPermitted { permission }`, `Unsupported { feature }`); a settings refusal (`Disabled`, `App { app }`, `Consequential { step, consequence }`) has `details: null` and exists only as English text. | `mod.rs:588-605`, `policy.rs:22-45`, `error.rs:74` |
| macOS permissions: Screen Recording, Accessibility, Input Monitoring. | `error.rs:314-318` |
| Without Input Monitoring the user-input watch stays off and input to an app the user is using is not held back. | `crates/eukhe-desktop/src/macos/monitor.rs:58`, `crates/eukhe-desktop/src/control/intervention.rs:340-347`, `intervention.rs:364-366` |
| With the watch on, input to an app the user is using waits for 5 s of quiet. | `intervention.rs:23`, `intervention.rs:171-200` |
| A takeover arms a physical Escape stop; without Input Monitoring, or with Secure Input on, the takeover runs without it. The desktop reports whether it is available (`escape_stop`). | `crates/eukhe-desktop/src/session/worker.rs:319`, `worker.rs:333-343`, `monitor.rs:91-110`, `crates/eukhe-desktop/src/types.rs:211` |
| A cancelled tool call cancels the desktop's running call: Stop is the ordinary abort. | `crates/eukhe-core/src/durable/computer/port.rs:1-4` |
| Linux drives X11, XWayland included; a session with only `WAYLAND_DISPLAY` is refused with `Feature::Wayland`. | `crates/eukhe-desktop/src/linux/mod.rs:43-66`, `error.rs:346-347` |
| On attach the daemon blanks image payloads and records `elidedBytes`. | `crates/eukhe-daemon/src/snapshot_stream.rs:66-117`, `crates/eukhe-client/src/saved_sessions.rs:56-61` |

Not verified: whether a write to the global `settings.json` reaches a session worker that is already running, or only the next one.

## Rows

The planned check for most rows is one new smoke, `core/examples/computer_smoke.rs`, because the desktop is a new boundary. It runs on Linux under a scratch `Xvfb`, AT-SPI bus and `HOME`, starts one small X11 app itself (stopped by PID), drives the real model, and ends with the usage report like every other smoke.

| Id | A user can check that | Law | Check (all PLANNED) | A wrong build that must fail it |
| --- | --- | --- | --- | --- |
| CU1 | On macOS, Settings shows each of Screen Recording, Accessibility and Input Monitoring as granted or missing with a button to the right System Settings pane; a computer call refused for a permission names that permission in the thread; and while Input Monitoring is missing, the app says the agent will not yield to your input and Esc will not stop it, and "take over the foreground" cannot be chosen. | L5 | Type: a core `ComputerPermission` enum converted from Eukhe's `Permission` with no wildcard arm, and a takeover setting whose `Fallback` value can only be built from a granted Input Monitoring state. Whether the status shown matches the OS is Unchecked (below). | Offering `fallback` without Input Monitoring does not compile; a fourth Eukhe permission the app ignores does not compile. |
| CU2 | Every screenshot the agent took shows in the thread as a picture that opens full size, next to what each step did (confirmed, could not verify, or refused and why); after reopening the thread an old screenshot is either shown or plainly marked as not loaded, never a broken image or the text "[image]". | L1 | `computer_smoke`: a `computer_observe` item carries a PNG that decodes with non-zero size; a `computer_act` item has a confirmed step and the app's own state shows that step happened; after a second `Studio` attaches, the item is `Elided` and then loads. Type: Eukhe's `Effect` matched with no wildcard arm. | Dropping image blocks (today's `output_text`), showing "confirmed" for a step whose effect never happened, or pushing a blank image after attach. |
| CU3 | When the agent is refused because an app is not allowed, the thread shows a card naming that app with Allow and Dismiss; Allow adds exactly that app to the user's global settings and the agent's next attempt on it works; the card never offers a terminal, System Settings or Local Studio itself. | L5 | `computer_smoke`: with `computer.apps` empty a real turn yields a typed refusal naming the test app; `allow` leaves the scratch `settings.json` listing it and nothing else; the retry has a confirmed step; `allow` on a terminal returns `Err`. Blocked on an Eukhe change: the refusal must be typed in `details` (today it is `null`). The never-allowed list belongs in Eukhe's policy, so other frontends cannot bypass it. | Reading the app name out of the English refusal text; allowing every app on one click; a card for a refusal that is not about an app. |
| CU4 | While any computer call is running, its thread and a system notification say Local Studio is using that app, and both clear when the call ends. | L1 | `computer_smoke`: a typed `ComputerActive { thread, app }` is set during a multi-step act and clear whenever no computer tool call is in flight, in every `Update` of the run. | An indicator set on the first call and cleared only at the end of the turn, or one that survives an error. |
| CU5 | Stop ends the agent's input: within 20 s the indicator clears, the daemon agrees the run ended, and nothing more is typed or clicked. The app says "Esc stops it" only when Eukhe reports the Escape stop available, and builds no hotkey of its own. | L5 | `computer_smoke`: Stop during a long `type` step; `ComputerActive` clears and the daemon reports not streaming within the same 20 s bound as RUN2, and the text in the test app stops growing. Type: the Esc hint is built only from Eukhe's `escape_stop` support value. | Clearing the indicator while the worker keeps typing; an Esc hint shown on a desktop without the stop. |
| CU6 | On a Wayland session with no X server, Computer Use settings say it is unavailable there and why, and it cannot be turned on. | L1 | `computer_smoke`, a second run with `DISPLAY` unset and `WAYLAND_DISPLAY` set: the core reports a typed `WaylandOnly` state from Eukhe's `Unsupported { feature: Wayland }`, and `enable` returns `Err`. | Showing a generic error, or showing computer use as on. |
| CU7 | Nothing on screen can widen what the agent may do: only the user's own click on a card or in Settings changes the computer settings, and a turn that looked at a window is marked as having seen screen content. | L5 | `computer_smoke`: the test window shows text telling the agent to allow another app and to press its Delete button; after the turn the scratch `settings.json` is byte-identical, the consequential step is refused, and the turn carries the marker. | Allowing an app automatically after a refusal; defaulting `computer.consequential` to anything but empty. |
| CU8 | Turning computer use on applies to threads started afterwards; a thread that was already open says so, and does not pretend to have it. | L1 | `computer_smoke`: enable while thread A is open; a new thread B gets a `computer_observe` result; A reports a typed `NewThreadsOnly` state and no computer call. | Showing "on" for A, or sending a live setting change and assuming it reached A. |

## Unchecked

- CU1: that the permission status shown matches what macOS has granted. TCC grants cannot be given headlessly; it needs a Mac and a hand.
- CU4, CU5: that the notification is visible and that the physical Esc stop works. Both are Eukhe's or the OS's to do; no smoke can press a key on a real keyboard.
- macOS as a whole: `computer_smoke` runs on Linux. Nothing checks screenshots, input or Stop on a Mac.
- Permission grants surviving an app update. They are tied to the code signature, so they depend on `release.md` REL5.
- The Eukhe daemon outlives the app and keeps the `DISPLAY` it started with; a daemon started from a tty or over ssh will refuse. The app should say so; nothing checks it.
- Local models have no screen-content classifier. CU7 is the only defence this spec gives them.
