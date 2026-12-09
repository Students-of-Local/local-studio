# Computer use

Laws, row format and branches: `README.md`. One row is built: CU2, screenshots in the transcript, on branch `cu-transcript`. Every other row is PLANNED and says what it waits for; no code may land for a row before its check does.

Local Studio adds no computer-use engine. Eukhe's three tools do the work inside the session worker; the GUI shows what they did, lets the user set what they may do, and stops them. The owner chose the run report and undo over approval prompts, so nothing here asks before an action: the bounds are the user's settings, and the safety is seeing and stopping.

## What Eukhe gives

Read at tag `eukhe-v0.10.88`, which branch `eukhe-v0.10.88` pins (`main` still pins `eukhe-v0.10.73`, before computer use shipped in `eukhe-v0.10.83`). Five of the eight rows wait for an Eukhe change: see Blocked on Eukhe. Local Studio never restates these: a rule every frontend needs lands in Eukhe.

| Fact | Where |
| --- | --- |
| Three tools: `computer_windows`, `computer_observe`, `computer_act`. | `crates/eukhe-core/src/durable/computer/mod.rs:65-67` |
| A session has the tools only if `computer.enabled` was on when it opened. | `mod.rs:252-255` |
| Settings are global, `persist: false`, never set by a project or an agent: `computer.enabled` (off), `computer.apps` (empty: none, matched by name ignoring ASCII case), `computer.takeover` (`refuse`), `computer.consequential` (empty: every one refused). | `crates/eukhe-core/src/settings/cvar/table.rs:1413-1457` |
| The app list, takeover and consequential settings are read at each call. | `crates/eukhe-core/src/durable/computer/policy.rs:70-79` |
| A step naming a consequential action the settings do not allow refuses the whole batch before any step runs; text on screen never authorizes it. | `policy.rs:34-36`, `policy.rs:97-112` |
| A result is a text block plus the screenshot as a base64 PNG image block, with typed `details`. | `mod.rs:563-584` |
| Each step reports `Confirmed`, `Unverifiable` or `Refused`. | `crates/eukhe-desktop/src/error.rs:37-44` |
| A desktop refusal is typed in `details` (`NotPermitted { permission }`, `Unsupported { feature }`); a settings refusal (`Disabled`, `App { app }`, `Consequential { step, consequence }`) has `details: null` and exists only as English text. Seen in a real run at this pin: the refusal for an app that is not allowed arrived with no `details`. | `mod.rs:588-605`, `policy.rs:22-45`, `error.rs:74` |
| macOS permissions: Screen Recording, Accessibility, Input Monitoring. | `error.rs:314-318` |
| Without Input Monitoring the user-input watch stays off and input to an app the user is using is not held back. | `crates/eukhe-desktop/src/macos/monitor.rs:58`, `crates/eukhe-desktop/src/control/intervention.rs:340-347`, `intervention.rs:364-366` |
| With the watch on, input to an app the user is using waits for 5 s of quiet. | `intervention.rs:23`, `intervention.rs:171-200` |
| A takeover arms a physical Escape stop; without Input Monitoring, or with Secure Input on, the takeover runs without it. The desktop reports whether it is available (`escape_stop`). | `crates/eukhe-desktop/src/session/worker.rs:319`, `worker.rs:333-343`, `monitor.rs:91-110`, `crates/eukhe-desktop/src/types.rs:211` |
| A cancelled tool call cancels the desktop's running call: Stop is the ordinary abort. | `crates/eukhe-core/src/durable/computer/port.rs:1-4` |
| Linux drives X11, XWayland included; a session with only `WAYLAND_DISPLAY` is refused with `Feature::Wayland`. | `crates/eukhe-desktop/src/linux/mod.rs:43-66`, `error.rs:346-347` |
| On attach the daemon blanks image payloads and records `elidedBytes`. | `crates/eukhe-daemon/src/snapshot_stream.rs:66-117`, `crates/eukhe-client/src/saved_sessions.rs:56-61` |

Not verified: whether a write to the global `settings.json` reaches a session worker that is already running, or only the next one.

## Blocked on Eukhe

Local Studio pins two Eukhe crates, `eukhe-client` and `eukhe-types` (root `Cargo.toml`). At `eukhe-v0.10.88` neither says anything about computer use: `Permission`, `Effect`, `Feature` and `escape_stop` exist only in `eukhe-desktop` (`error.rs:314`, `error.rs:37`, `error.rs:333`, `types.rs:211`), which only `eukhe-core` depends on, and the daemon protocol reports no desktop state. A permission belongs to "the app that runs eukhe" (`error.rs:73`), which is the daemon, so a probe from the GUI process would be a reimplementation in the wrong process. Local Studio therefore cannot name these types, and Settings cannot learn a permission, the Escape stop or a Wayland-only desktop before a tool call runs.

Three Eukhe changes come first. Each lands in the eukhe repo and reaches here through a pin bump; no row below may be coded around a missing one. The first build of CU2 did code around change B, by reading the `details` JSON by string key; that typed-`details` parsing was taken out again. What is left on `cu-transcript` is not free of the same kind of coupling: `core/src/computer.rs` matches Eukhe's three tool names as string constants (`computer_windows`, `computer_observe`, `computer_act`) and reads the arguments out of a `serde_json::Value` by string key (`window`, then `app`, `title`, `id`), ending in `None` for anything else. `eukhe-types` exports the image blocks, and a tool's name and arguments only as a string and untyped JSON, so an Eukhe that renames a tool or an argument is not a compile error here (Unchecked, and change B).

| Eukhe change | Rows that wait for it |
| --- | --- |
| A. The daemon protocol reports the desktop's support: each permission as granted or missing, whether the Escape stop is available, and an unsupported desktop with its `Feature`. | CU1, CU5 (the Esc hint only), CU6 |
| B. The computer result types (`Effect`, `Permission`, `Feature` and the shape of `details`) are exported through `eukhe-types`, and with them the three tool names and the argument type that names a window, so `core/src/computer.rs` stops matching them as strings. | CU1, CU6, CU9, and the string matching CU2 is built on |
| C. A settings refusal is typed in `details` (today `null`), and the never-allowed apps are in Eukhe's policy. | CU3 |

Not proposed: pinning `eukhe-desktop` as a third crate. It would link the desktop drivers into both GUIs and still not tell the GUI what the daemon was granted. If the owner prefers it for change B, the pin rule in `AGENTS.md` changes in the same PR.

CU4, CU8 and the Stop half of CU5 wait for no Eukhe change. They are not built.

## Rows

One smoke carries every check here, `core/examples/computer_smoke.rs`, because the desktop is a new boundary. As built on `cu-transcript` it runs on Linux inside `nix develop ./linux` (which now brings the AT-SPI bus, `pkgs.at-spi2-core`) under a scratch `Xvfb`, D-Bus session and `HOME`, starts `gtk4-demo` twice (two windows of different sizes, each stopped by PID), drives the real model and ends with the usage report. On `gate-ci` the gate's `smokes` check runs it first, on Linux, that way (`gate.md` G5).

### Built

| Id | A user can check that | Law | Check | A wrong build that fails it |
| --- | --- | --- | --- | --- |
| CU2 | Every screenshot a tool returned shows in the thread as a thumbnail, never as the text "[image]", and opens as the full picture that same call took. After the app restarts, each old screenshot is plainly marked as not loaded, and loading one shows that call's own picture and changes no other row. | L1 | Branch `cu-transcript`. `computer_smoke.rs:allowed`: one real `computer_observe` of each window; each row must carry exactly one `ToolImage::Shown` thumbnail 4 s after the turn and no "[image]" text; `computer_smoke.rs:load_own`: `load_tool_image` for each call id must return a PNG whose 512-pixel downscale equals that row's thumbnail pixel for pixel, and the two PNGs must differ; an index past the image, the call id asked of another thread, and another thread's call id must each return nothing. `computer_smoke.rs:reopened`: on a new `Studio` both rows must be `ToolImage::NotLoaded`; loading one must give that row the thumbnail it had before and leave the other not loaded. `computer_smoke.rs:refused` is the control: with the app not allowed, no image may show, load or be in the session files. | Dropping image blocks (the build before this one); loading by position and not by call id; ignoring the image index; marking the first tool card instead of the call's; showing a blank or broken image after a restart. The middle three were planted by the builder and each failed the smoke; that run is the builder's record, not repeated here. The gate's selftest plants one more, loading every call id but the one asked for (`wrong-screenshot-loaded`), and it was rejected by `computer_smoke` on the scratch merge `gate-ci-verify` (`gate.md` State). |

What CU2 does not cover, each under Unchecked: a screenshot staying on screen when the core re-attaches an open thread, the undecodable state `ToolImage::Unreadable`, the click in the real window, and macOS.

### Planned

| Id | A user can check that | Law | Check (PLANNED) | A wrong build that must fail it | Waits for |
| --- | --- | --- | --- | --- | --- |
| CU9 | Next to each screenshot the thread says what each step did: confirmed, could not verify, or refused and why. | L1 | `computer_smoke`: a `computer_act` item has a confirmed step and the test app's own state shows that step happened. Type: the `Effect` that `eukhe-types` exports, matched with no wildcard arm. | Showing "confirmed" for a step whose effect never happened; a new Eukhe effect the app shows as nothing. | B. This was the second half of CU2 as first written. Nothing of it is on `cu-transcript`: no `computer_act` call is made, and a computer call shows only its target window and, when it failed, Eukhe's own text. |
| CU1 | On macOS, Settings shows each of Screen Recording, Accessibility and Input Monitoring as granted or missing with a button to the right System Settings pane; a computer call refused for a permission names that permission in the thread; and while Input Monitoring is missing, the app says the agent will not yield to your input and Esc will not stop it, and "take over the foreground" cannot be chosen. | L5 | Type: a core `ComputerPermission` enum converted with no wildcard arm from the `Permission` that `eukhe-types` exports, its state read from the daemon's report, and a takeover setting whose `Fallback` value can only be built from a granted Input Monitoring state. Whether the status shown matches the OS is Unchecked (below). | Offering `fallback` without Input Monitoring does not compile; a fourth Eukhe permission the app ignores does not compile. | A, B |
| CU3 | When the agent is refused because an app is not allowed, the thread shows a card naming that app with Allow and Dismiss, and the refusal alone changes nothing. Allow adds exactly that app to the user's global settings and the agent's next attempt on it works; the card never offers a terminal, System Settings or Local Studio itself. | L5 | `computer_smoke`: with `computer.apps` empty a real turn yields a typed refusal naming the test app; with no call from the user the scratch `settings.json` is byte-identical to what it was before the turn; `allow` then leaves it listing that app and nothing else; the retry has a confirmed step; `allow` on a terminal returns `Err`. | Allowing an app automatically after a refusal; reading the app name out of the English refusal text; allowing every app on one click; a card for a refusal that is not about an app. | C. Today's `computer_smoke.rs:refused` is not this check: it asserts only that a refused call leaves no image. No Local Studio code writes `settings.json` for computer use yet; the smoke writes it itself (`computer_smoke.rs:allow`). |
| CU4 | While any computer call is running, its thread and a system notification say Local Studio is using that app, and both clear when the call ends. | L1 | `computer_smoke`: a typed `ComputerActive { thread, app }` is set during a multi-step act and clear whenever no computer tool call is in flight, in every `Update` of the run. | An indicator set on the first call and cleared only at the end of the turn, or one that survives an error. | Nothing. Not built. |
| CU5 | Stop ends the agent's input: within 20 s the indicator clears, the daemon agrees the run ended, and nothing more is typed or clicked. The app says "Esc stops it" only when Eukhe reports the Escape stop available, and builds no hotkey of its own. | L5 | `computer_smoke`: Stop during a long `type` step; `ComputerActive` clears and the daemon reports not streaming within the same 20 s bound as RUN2, and the text in the test app stops growing. Type: the Esc hint is built only from the Escape-stop value in the daemon's report. | Clearing the indicator while the worker keeps typing; an Esc hint shown on a desktop without the stop. | A, for the Esc hint. The Stop half waits for CU4's indicator only. Not built. |
| CU6 | On a Wayland session with no X server, Computer Use settings say it is unavailable there and why, and it cannot be turned on. | L1 | `computer_smoke`, a second run with `DISPLAY` unset and `WAYLAND_DISPLAY` set: the core reports a typed `WaylandOnly` state from the daemon's report of `Feature::Wayland`, and `enable` returns `Err`. | Showing a generic error, or showing computer use as on. | A, B |
| CU8 | Turning computer use on applies to threads started afterwards; a thread that was already open says so, and does not pretend to have it. | L1 | `computer_smoke`: enable while thread A is open; a new thread B gets a `computer_observe` result; A reports a typed `NewThreadsOnly` state and no computer call. | Showing "on" for A, or sending a live setting change and assuming it reached A. | Nothing. Not built: there is no Computer Use setting in the app at all, on any branch. |

## Unchecked

- CU2: a screenshot already on screen staying there when the core re-attaches the open thread. Eukhe blanks image payloads on every attach, and `core/src/transcript.rs:keep_images` carries shown thumbnails over. The smoke waits 4 s after the turn and requires the thumbnails, but nothing in the `Studio` API forces a re-attach, so a build without the carry-over fails only on the runs where one happens: the builder saw it pass 4 of 4 with the carry-over removed. A deterministic check needs a way to force a re-attach, which Eukhe would have to give.
- CU2: the tool names and argument keys `core/src/computer.rs` matches as strings. `computer_smoke` requires `ToolKind::Computer` and finds each row by its summary `gtk4-demo: <window title>` (`computer_smoke.rs:observed`), so a renamed `computer_observe`, `window`, `app` or `title` fails the smoke, at run time: on a push that changes `core/` once `gate-ci` has landed, and until then only when someone runs it. Nothing exercises `computer_windows`, `computer_act` or the `id` fallback: a rename there shows a computer call as an ordinary tool card with no target, and no check fails.
- CU2: `ToolImage::Unreadable` (an image present but not decodable). No real tool produced one; it has been seen only in a GTK fixture snapshot.
- CU2: the click that opens a screenshot in the real window. The smoke calls `load_tool_image` on the core; no GUI smoke clicks a thumbnail or the "Image not loaded · Load" button.
- CU2: the transcript shows a 512-pixel thumbnail and fetches the full PNG on request. That the thumbnail is small enough to scroll and the full image arrives fast enough to use is not measured.
- CU1: that the permission status the daemon reports, and the app shows, matches what macOS has granted. TCC grants cannot be given headlessly; it needs a Mac and a hand.
- CU4, CU5: that the notification is visible and that the physical Esc stop works. Both are Eukhe's or the OS's to do; no smoke can press a key on a real keyboard.
- macOS as a whole: `computer_smoke` runs on Linux. Nothing checks screenshots, input or Stop on a Mac, and the Swift written for CU2 on `cu-transcript` has never been compiled.
- Permission grants surviving an app update. They are tied to the code signature, so they depend on the Developer ID signing in `release.md` (Outside the laws).
- The Eukhe daemon outlives the app and keeps the `DISPLAY` it started with; a daemon started from a tty or over ssh will refuse. The app should say so; nothing checks it. A session worker can also outlive a force-stopped daemon (seen once after `computer_smoke`; a known Eukhe issue, `README.md` Unchecked), and what it may still do to the desktop was not looked at.
- That text on screen cannot widen what the agent may do, and that a consequential step is refused. Both are Eukhe's policy, not Local Studio code: a step is refused only when the model itself tags it with a consequence the settings do not allow (`policy.rs:97-112`), and the empty default is Eukhe's (`table.rs:1449-1457`). A smoke here would pass or fail on whether the model obeyed the injected text, which `AGENTS.md` forbids asserting. The former row CU7 claimed this; its one deterministic assertion (a refusal alone leaves `settings.json` untouched) is planned in CU3, and the id is retired.
- Marking a turn that looked at a window as having seen screen content. No check was found that a wrong build fails without a new Eukhe report, so it is not a row.
- Local models have no screen-content classifier. Their only bounds are Eukhe's settings: the allowed apps and the consequential list.

## Open owner decisions

Listed, not decided.

- CU9: land Eukhe change B first, or amend the row to allow reading Eukhe's `details` JSON by string key at this pin. The builder did the second, then removed it, because a new Eukhe effect or refusal would then not be a compile error.
- CU2 and change B: the same argument applies to what was kept. `core/src/computer.rs` still names Eukhe's three tools and four argument keys as strings. Either change B grows to export them, or the owner accepts that coupling for CU2 at this pin, as every other tool card's name already is.
- Change B by another route: pinning `eukhe-desktop` as a third crate (see Not proposed, above).
- CU2: whether to ask Eukhe for a way to force a re-attach, so the carry-over of shown screenshots can be checked on every run.
- CU4, CU8 and the Stop half of CU5 wait for nothing: whether to build them now, before the rows that need Eukhe changes A, B and C.
- Whether the run report and Undo (`README.md` CNV6, CNV7) are enough safety for computer use without CU3, CU4 and CU5: today a thread can use the screen with no indicator, and the only way to allow an app is to edit Eukhe's `settings.json` by hand.
