# Your phone

Litter is the phone app of Local Studio. Paired once, it shows every thread on this machine, live,
and continues them: read, send, steer, stop, start, review the changes, commit and push.

The threads keep running on this machine. The machine has to be awake and Local Studio, or
`local-studio-host`, has to be running on it.

## Pair a phone

1. Open Settings › Phone and turn on **Remote access**. It is off until you do.
2. Choose **Pair a Phone…** and scan the code with Litter. A code lets in one phone and runs out
   after ten minutes.

A paired phone can do what you can do in the app, including starting a thread whose agent runs
commands as you. Pair only phones you trust. **Remove** a phone on the same page and it loses access
at once.

## How the phone reaches this machine

| Route | Set up |
| --- | --- |
| Same network | Nothing. A firewall on this machine must let in TCP port 18092. |
| Tailscale | Install Tailscale on both devices and sign in to the same tailnet. |
| Your own Cloudflare Tunnel | See below. |

The phone knows every address listed on the page, uses the best one that answers and moves to a
better one when it can. The traffic is encrypted between the phone and this machine with keys only
those two hold, on every route.

### Cloudflare Tunnel

1. Install `cloudflared` on this machine, then create a tunnel of your own whose public hostname
   points to `http://localhost:18092`.
2. Enter its address, such as `https://studio.example.com`, on the Phone page.
3. To keep everyone else away from that address, protect it with a Cloudflare Access application and
   a service token, then enter the token's client id and secret beside the address. They are part of
   the pairing link, so treat that link as a password.

Phones paired before you added the tunnel learn its address the next time they connect. An Access
token added later reaches them only when you pair them again.

## Without a window

On a server, `local-studio-host --pair` serves the threads and prints the pairing code in the
terminal. `--project <folder>` adds a project, `--tunnel <https url>` enters a tunnel. Do not run it
beside the desktop app on the same data folder.

## Good to know

- A message written without a connection stays on the phone and is sent once, when the connection is
  back. If the host stopped at the wrong moment, Litter says that the message may have been sent, and
  you decide whether to send it again.
- Stop, Undo, Push and the like work only while connected. Without a connection Litter says so and
  keeps nothing for later.
- The phone keeps the thread list and the last 40 threads you opened, for reading offline.
- Notifications arrive while Litter is open or was just closed. There is no push service.
