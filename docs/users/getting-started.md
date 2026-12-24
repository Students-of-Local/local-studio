# Getting started

## Install

### Download a release

Each release has two downloads, one per platform, under names that never change:

- Linux x64: `local-studio-linux-x64.tar.gz`
- macOS arm64 (Apple Silicon): `LocalStudio-macos-arm64.zip`

Get them from localstudio.ai, which offers the platforms the newest release lists, or from the
fixed links:

- `https://github.com/Students-of-Local/local-studio/releases/latest/download/local-studio-linux-x64.tar.gz`
- `https://github.com/Students-of-Local/local-studio/releases/latest/download/LocalStudio-macos-arm64.zip`

What to expect today:

- A release is cut by hand by a repo administrator and stays a draft until a person publishes
  it, so `latest` may not exist yet. Then build from source (below).
- No macOS build machine is connected yet, so a release holds the Linux download alone and the
  macOS link answers "not found". Build the macOS app from source until a release carries it.

### Verify a download

Each release also carries `SHA256SUMS` (one line per download: its sha256 and its name) and
`release.json` (the version, tag, commit, and each download's name, link and sha256). The hashes
are the ones the build machine computed.

Check the hash, with `SHA256SUMS` in the same folder as the download:

```sh
sha256sum -c --ignore-missing SHA256SUMS
```

That only proves the file matches a list from the same place. To check that GitHub's release
workflow built it from this repo, use the GitHub CLI:

```sh
gh attestation verify <file> --repo Students-of-Local/local-studio
```

### Linux

The release download is self-contained: it carries its own GTK, libadwaita, WebKitGTK and the
`eukhe` binary, and runs them under a bundled bubblewrap. It is about 500 MB.

```sh
tar xzf local-studio-linux-x64.tar.gz
./local-studio/local-studio
```

The first start adds Local Studio to your applications menu, so open it from there afterwards.
Keep the `local-studio` folder where it is: that folder is the app.

You download it once. When a newer release is out, the sidebar shows Update. Nothing is downloaded
before you click it. The app then checks that GitHub's release workflow built the download, installs
it and restarts by itself. If the restart would lose something, such as an open terminal, the button
says Restart instead and waits for you.

Your threads, settings and unsent text stay, and running threads go on during the update.
Settings › General › About shows the version and has Check for Updates.

Requirements and limits:

- Unprivileged user namespaces must be allowed. Ubuntu 24.04+ asks for that once: the first start
  asks for your password in a window, or in a terminal prints the command to run
  (`sudo <folder>/local-studio --allow-on-ubuntu`). It writes the
  AppArmor profile `/etc/apparmor.d/local-studio` for this folder, so run it again only if you
  move the folder.
- `bun` on `PATH`, only for the Local controller.
- It has been started on Debian 13, Ubuntu 22.04 and Ubuntu 24.04.
- No GL driver is bundled: expect CPU rendering outside NixOS.
- Everything the app starts runs in its namespace, including agent commands and terminals.
  `sudo` and other setuid programs do not work there.
- Browser use stays greyed out in the release download: it does not ship the browser server.
  Use a source build for it (see [Reference](reference.md#browser-use)).

Build from source instead (needs Nix):

```sh
nix develop ./linux
cd linux
cargo build
nu bundle.nu
target/debug/bundle/local-studio
```

`local-studio --version` prints the version. `local-studio guide` prints the agent guide.

`cargo build` alone gives `target/debug/local-studio`, but without `nu bundle.nu` it carries no
inference-optimisation skill, so Optimize… stays greyed out.

### macOS

The release zip holds `LocalStudio.app`, signed with a Developer ID and notarized by Apple.
Until a release carries it, build it:

```sh
nu macos/build.nu --configuration Release
open macos/build/Release/LocalStudio.app
```

Needs macOS 26+ on Apple Silicon, Xcode 26+, Rust 1.98, Nushell and Bun. The build fetches the
pinned Eukhe release and checks it against the hash committed in the repo.

## First launch

On first launch the app starts the Eukhe daemon. While no project exists and onboarding is
not done, it shows a welcome:

- Linux: a Welcome dialog with provider status, Add Provider, Add or Clone a project, and
  notifications.
- macOS: a sheet with the steps Welcome, Daemon, Providers, Project, Done.

Eukhe also fetches its Python kernel at first launch. If that fails a banner offers Retry.
Settings › General › Diagnostics shows its state and an Install button.

## Add a provider

You need at least one model.

- API key: Settings › Providers, paste the key for a built-in provider. Keys go to Eukhe's
  `auth.json` (mode 0600).
- Subscription sign-in: run `eukhe` in a terminal and use `/login`. The app has no sign-in screen.
- Custom endpoint: Settings › Providers, add an OpenAI-compatible, OpenAI Responses or
  Anthropic endpoint. Test Connection lists its models. Endpoints go to Eukhe's `models.json`.
- Local fleet: engines running under the Local controller show in Settings › Providers and can
  be used with one click.

New models appear in the model picker right away.

## Add a project

- Linux: the folder+ button at the top of the sidebar, then Add Folder or Clone Repository.
- macOS: File › Add Project or File › Clone Repository.

## First thread

1. Press Ctrl+N (Linux) or ⌘N (macOS) for a new thread, or Ctrl/⌘+T for a new thread in the
   current project.
2. Pick a model (Ctrl/⌘+Shift+M) and type a prompt. Send.
3. Watch the timeline: each tool call shows as a card.
4. Press Stop to end a run. The thread leaves Working within 20 s.
5. On the newest prompt's turn summary, Diff shows what changed and Undo puts the project back.
   Undo restores the whole project, including your own edits and other threads' files since
   that prompt. It asks first.

You can close the window. The run continues in the daemon and shows when you reopen.

## The Local fleet

The Local controller runs your local inference engines (vLLM, SGLang and others).

1. Settings › Local: set the controller URL and fleet key, or start the bundled controller
   (port 18091; needs `bun`).
2. Add machines, deploy or connect over a tailnet, download models from the registry.
3. Open the Local page (Linux: the server button in the sidebar footer, or Open Local in
   Settings › Local; macOS: View › Local) for live speed, memory and GPU figures.

See [docs/controller.md](../controller.md) for the controller itself.

## Where your data lives

- Local Studio state: `~/.local/share/local-studio` on Linux (`$XDG_DATA_HOME/local-studio` if
  set), `~/Library/Application Support/Local Studio` on macOS. `LOCAL_STUDIO_DATA_DIR`
  overrides it. Autocomplete words are in `autocomplete.json` there.
- Sessions, keys (`auth.json`), endpoints (`models.json`) and Eukhe settings: Eukhe's agent folder.

## Next

- [Recipes](recipes.md) for common tasks, [Troubleshooting](troubleshooting.md) when
  something does not work, and the [Reference](reference.md) for everything else.
