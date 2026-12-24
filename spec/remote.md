# Remote access

Laws, row format and branches: `README.md`. Paths are relative to `core/examples/` unless they
start with `core/src/` or `remote/src/`.

A phone pairs with a Local Studio once and then shows and continues its threads. The core listens
on one TCP port (`remote/src/wire.rs:DEFAULT_PORT`, 18092) while remote access is on; it is off
until the user turns it on. The phone reaches that port over the local network, over Tailscale, or
through a Cloudflare Tunnel the user runs. No server of ours is involved.

- Encryption: every connection is a Noise IK handshake (`remote/src/channel.rs`) inside a
  WebSocket, so a tunnel or proxy in between carries bytes it cannot read. The pairing link holds
  the host's public key, the addresses and a code that works once within ten minutes. After that
  the host knows the phone by its key (`remote.json` in the data dir, mode 0600).
- One core, many viewers: `core/src/mailbox.rs` gives the GUI and each phone its own queue and its
  own open thread, so a phone never moves the desktop's selection.
- What crosses the wire is typed (`remote/src/wire.rs`). A reopened thread sends only the items
  whose hash the phone does not have, a streamed answer sends only the text it grew by, and a phone
  that comes back is sent only the threads that changed since the list it was last told
  (`core/src/remote/view.rs:Told`, kept while the host runs).
- The phone's side (`remote/src/phone.rs`) keeps an outbox and sends each action again, under the
  same id, until the host answers. The host (`core/src/remote/session.rs:Ledger`) writes the id to
  disk before it acts and answers a repeated id from there, so a lost connection or a restart of
  the host never makes it act twice. Eukhe itself does not recognise a repeated prompt, so when it
  gives no answer the core says so (`core/src/studio.rs:UNANSWERED`) and does not send it again.
  `phone.rs:waits` says how long each action may wait for a connection: messages until they are
  sent, changes to the list or the model while the app runs, and everything that acts on the
  moment (Stop, Undo, Push) only while the link is up.
- A message crosses the wire in parts of 16 KiB and each part that arrives shows the link is alive,
  so a long thread takes the time it needs, and a dead link is still noticed in 22 s.
- What a phone sends that is larger than 32 KiB, such as a photo, goes in pieces the host confirms
  (`remote/src/phone.rs:hand`), with at most 128 KiB unconfirmed. After a cut the phone asks how much
  the host holds and goes on from there. Actions that act on the moment do not wait for it.

## Rows

| Id | A user can check that | Law | Check |
| --- | --- | --- | --- |
| REM1 | No phone gets in without a pairing link made on this machine while remote access is on, and a link lets in one phone. | L5 | `remote_smoke.rs:drive`: `pair_device` must fail while remote access is off; after the first phone paired, a second phone with the same link must get `PairFailed`, never `Paired`, and the host must list one device. Fails a build that keeps the code valid after its first use. |
| REM2 | The phone and the desktop show the same thread: the same items in the same order with the same text. | L1 | `remote_smoke.rs:same_as_host` compares both transcripts of a real thread item by item, once live and once after the phone app was restarted. Fails a build that loses, repeats or reorders an item. |
| REM3 | A connection cut in the middle of a turn loses nothing: the run goes on, the phone reconnects by itself, and a message written while it was away is sent. | L2 | `remote_smoke.rs:drive` turns remote access off while a real `sleep 8` command runs, sends a message from the phone, turns it on again and requires the link back within 20 s with no call from the app, the open thread live 20 s after that, then the command's output, the message once and its reply. A Stop pressed while cut off must be refused at once: a build that keeps it for later ends the run, and the output never comes. |
| REM4 | A message sent again under one id runs once, also when the host restarted in between. | L2 | `remote_smoke.rs:copies` sends the same `Up::Do` over two connections, and once more after the core was restarted; the thread must hold that user message once and not be working. Fails a build that admits each copy, and one that keeps the ids in memory. |
| REM7 | Scanning a link that leads nowhere does not lose a host that is already paired. | L2 | `remote_smoke.rs:drive` pairs the connected phone again with the host's key and a dead address; it must get `PairFailed` and stay online with its one host. |
| REM8 | A thread that was never opened on the phone can be read there without a connection. | L1 | `remote_smoke.rs:drive` writes a saved thread on the host, never opens it, and once the phone rests opens it on the phone, which must show its last answer from the phone's own copy. Fails a build that saves only opened threads. |
| REM9 | A search result on the phone opens at the message it was found in. | L1 | `remote_smoke.rs:drive` searches for a word 110 turns back in that thread and opens the result; the item at `Change::Place` must be the message with the word. Fails a build that opens the end of the thread. |
| REM10 | On a slow connection a photo holds up no Stop, and after a cut its upload goes on where it was. | L2 | `remote_smoke.rs:upload` sends a real photo of about 430 KB over a relay that passes 60 KB/s. A Stop pressed meanwhile must be confirmed within 4 s and before the photo is there; the link is then cut with three fifths sent, and the photo must arrive once, with less than a quarter of it sent twice. Fails a build that sends the photo as one message, and one that starts over. |
| REM5 | Opening a thread on the phone never opens it on the desktop. | L1 | `remote_smoke.rs:Pair::pump` records every transcript update the desktop gets for a thread it did not open; `drive` requires none while the phone has its own thread open. |
| REM6 | A phone removed on the host is cut off at once and told so. | L5 | `remote_smoke.rs:drive` calls `remove_device` and requires `LinkState::Refused` on the phone within 20 s and no device on the host. |

## Unchecked

- L2: `phone.rs:start_anywhere` starts a thread on the connected computer with the most idle
  processor time (`core/src/remote/session.rs:load`) among those that have the project and the
  model. The smoke has one computer. Tried by hand with two hosts that read a made-up load
  (2026-12-23): the idle one was chosen, the other after the loads were swapped, the one left when
  the idle one was gone, and with both gone the message came back. Free memory and the graphics card
  are not looked at.
- L1: how little a phone that comes back is sent. Tried by hand with 852 threads (2026-12-23): one
  changed thread cost 461 bytes, the whole list 17 670, and both gave the same list.
- L1: the phone saves the last page of the 8 newest threads (`phone.rs:AHEAD`) while it is open.
  Reading a thread the host has not loaded starts its Eukhe worker, which Eukhe stops again when
  it has been idle for a while.
- Every route but a direct one. A Cloudflare quick tunnel was tried by hand (2026-12-23): 20
  questions took 142 ms at the median and 190 ms at worst, and a tunnel gone silent was noticed in
  6 s. Tailscale, Cloudflare Access and a real phone were not.
- The two phone apps, which live in the Litter repo. Its CI job `android-flow` drives the Android app
  in an emulator against this host, with the network lost and the host restarted.
- L5: a paired phone can do what the user can do in the app, including starting threads whose
  tools run commands. There are no scopes and no approval per device.
- L5: a pairing link older than ten minutes is refused (`core/src/remote.rs:CODE_FOR_MS`). Read,
  not checked.
- L2: the core killed (`SIGKILL`) between taking an action and finishing it. The phone is told that
  it may already be done (`core/src/remote/session.rs:INTERRUPTED`).
- L2: a prompt Eukhe never answered. The phone and the desktop are told that it may have been sent.
- L1: a phone gets no notification while its app is closed: there is no push service.
- Two Local Studios on one data folder are warned about (`core/src/studio.rs:SHARED_FOLDER`), not
  prevented.
