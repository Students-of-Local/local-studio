# Releases

Laws, row format and branches: `README.md`. Every row serves L4 Provenance: every byte the app downloads or executes is verified against a hash committed in this repo. Three rows are built, on branches `eukhe-hash` and `release`; one is PLANNED. Release behavior that concerns no hash is under Outside the laws, without an id.

Built is not run. The release workflow has never run on GitHub and no release exists; its steps were run only as bash taken out of the YAML, against planted inputs. Nothing here has run on a Mac.

## Today

- `main` has no release, tag, workflow or hook, and its `eukhe.nu:fetch` compares the Eukhe tarball only with the `SHA256SUMS` of the same release.
- Branch `eukhe-hash` commits `eukhe.sha256` and checks every app build against it (REL3).
- Branch `release` adds `release.nu`, `assets.json` and `.github/workflows/release.yml` (REL1, REL6). As it stands the workflow refuses every tag, because the gate workflow it asks for exists on no branch (`gate.md` G7).
- At launch the app runs `eukhe kernel install` when no kernel is present (`core/src/workspace/kernel.rs:kernel_install`); Eukhe fetches uv, CPython and the packages and checks each against sha256 pins embedded in its own binary.
- The controller's tailnet deploy installs an unverified binary from another organisation's latest release (`controller/src/tailnet.ts:37-44`). Unchanged on every branch.
- Eukhe's releases carry `SHA256SUMS`, `release.json` and a Sigstore build-provenance attestation, so `gh attestation verify <file> --repo gildrb/eukhe` works for the pinned archives. Its macOS binary is not Apple-signed.

## Rows

| Id | A user can check that | Check | A wrong build that fails it | State |
| --- | --- | --- | --- | --- |
| REL3 | The `eukhe` an app build bundles, and the files shipped beside it (`rlm/`, `skills/`, `models.bundled.json`), are the ones whose hash is committed in `eukhe.sha256` for the tag in `Cargo.toml`. A build fails on a downloaded archive, a cached archive or an unpacked cache that differs in any file, name or mode; it repairs nothing and names what to remove. A release build refuses `EUKHE_BIN`. | Branch `eukhe-hash`. `eukhe.nu:pins`: `eukhe.sha256` must list exactly the archive and the `eukhe` inside it for each of three platforms of the pinned tag, and nothing else. `eukhe.nu:fetch`, on every build and with no network on a warm cache: the archive must hash to its line, the `eukhe` inside to its line, and the cached directory must equal a fresh unpack entry by entry (path, type, mode, sha256 or link target). `eukhe.nu:binary` with `--release` fails when `EUKHE_BIN` is set; `linux/bundle.nu:main` passes it for `--profile release`, `macos/build.nu:main` for `Release`, and `release.nu:main` refuses `EUKHE_BIN` itself. | A byte appended to the cached `eukhe`, to a file under `rlm/` or to the cached archive; a file added, removed, made executable or swapped for a link in the cache; a pin bump that relocks Cargo and leaves `eukhe.sha256` on the old tag; one hash line edited to a wrong value; a release bundle built with `EUKHE_BIN`. Each was planted by the builder on Linux and failed with exit 1. | Built. Not run on macOS. A wrong download from the network was not reproduced, only a wrong cached archive. |
| REL1 | Every asset of a release is in its `SHA256SUMS` and `release.json` with its sha256, and that hash is the one the build job computed on the runner that built it. | Branch `release`. `.github/workflows/release.yml:publish`: each build job reports its asset's sha256 as a job output; the publish job fails unless each artifact holds exactly the named asset and its `SHA256SUMS`, the asset re-hashes to the job output, and the `SHA256SUMS` that travelled with it says the same; it then writes the merged `SHA256SUMS` and `release.json` and attests every file in `out/`. | An asset changed between build and publish, alone or together with its `SHA256SUMS`; a `SHA256SUMS` changed alone; an extra file in an artifact; an extra artifact; a platform missing. Each was planted against the step run as bash and failed. | Built, never run on GitHub: job outputs, `toJSON(needs)`, the artifact layout and the attestation step are unexercised. That `gh attestation verify <asset> --repo <owner>/<repo>` passes for a published asset is therefore not known. |
| REL6 | A release is cut only from a commit of `main` tagged `v<version>` that the gate passed on every platform a release is built for. | Branch `release`. `.github/workflows/release.yml:admit`, before any runner builds: the tag must be `v` plus the version in `Cargo.toml`; the commit must be an ancestor of `origin/main`; and `.github/workflows/gate.yml` must have a successful run for that exact commit, triggered by `push`, holding a passing job named after each key of `assets.json`. `release.nu:main` also refuses a tree that differs from the commit and a `HEAD` without that tag. | A tag on a commit with no gate run, with a failed run, with a run of another commit, or with only a hand-started (`workflow_dispatch`) run; one platform's gate job skipped; a platform added to `assets.json` that the gate has no job for; a wrong tag name; a commit not on `main`. Each was planted against the step through a `gh` stand-in serving recorded GitHub JSON, and was refused. | Built, and refuses everything: no `gate.yml` exists on any branch, so against the real repository the step answers "no gate result can be read". Blocked on `gate.md` G7. The names it expects (`gate.yml`, event `push`, jobs `linux-x64` and `macos-arm64`) were chosen on branch `release`; the gate has to match them. |
| REL4 | The app downloads nothing at run time that is not checked against a hash shipped inside it. Two downloads exist. The Python kernel is fetched by the bundled `eukhe` and checked by it against pins embedded in that binary, so REL3 covers it and this repo adds no check of its own. A controller deployed to another machine is the build the app carries, or one whose hash the app carries. | PLANNED. Type: the deploy takes a `Verified` binary value that only the hash check constructs. Smoke: a new boundary (deploy over ssh), so one planned smoke: a stub release serving a wrong binary must make the deploy fail before anything is installed. | Today's `curl` with no hash; a hash fetched from the same place as the binary. | PLANNED. Not built on any branch; waits for nothing. |

`eukhe.sha256` is meant to be written only by `eukhe.nu:pin`, which downloads the three archives and records each only after `gh attestation verify <archive> --repo gildrb/eukhe` passes; the builder ran it and got a file identical to the committed one. That is a tool, not a check: see the first line under Unchecked.

## Outside the laws

Release behavior that concerns no hash, so it serves no law. The owner decides: name the law, or accept these as plain release checks. They had the ids REL2, REL5 and REL7, which are retired. All are on branch `release`.

| A user can check that | Check | A wrong build that fails it | State |
| --- | --- | --- | --- |
| The download links never change: `/releases/latest/download/<name>` serves each platform under one fixed name with no version in it. The names are the two in `assets.json`: `local-studio-linux-x64.tar.gz` and `LocalStudio-macos-arm64.zip`. There is no `linux-arm64` asset. | `assets.json` is the one list. `release.nu:main` takes its asset's name from it; `.github/workflows/release.yml:admit` hands the list to `publish`, which fails unless the uploaded artifacts are exactly one per key, each holding exactly that name, and fails on a name that contains the version. | A versioned or renamed asset; a platform dropped from a release; a platform in the list with no build job. Planted against the step as bash; each failed. | Built, never run on GitHub. The workflow creates a draft, so a link works only after a person publishes it. |
| The version the app shows is the release's version. | One source, `[workspace.package].version` in the root `Cargo.toml`. `release.nu:require-version`: the built Linux binary must print `local-studio <version>` and both version keys of the built macOS `Info.plist` must equal it; `release.nu:main` and `.github/workflows/release.yml:admit` require the tag to be `v<version>`. | `main`'s `0.0.0` in the plist beside `0.1.0` in Cargo; a tag that names another version. | Built. The Linux half ran (`release.nu --untagged`); the macOS half was read only. `controller/package.json` still carries its own `0.1.0`, which no user sees. |
| The macOS app opens on a clean Mac with no Gatekeeper warning. | `release.nu:macos`: refuses to build a release without a Developer ID identity and a notary profile; then `codesign --verify --deep --strict`, `notarytool submit --wait`, `stapler staple`, `stapler validate` and `spctl -a -vv` must each pass. | An ad-hoc signed inner binary; a missing staple. | Built, never run: no Mac. |
| The Linux asset does not load from `/nix/store`. | `release.nu:linux`: after resetting the loader and runpath it fails if either still names `/nix/store`. | A dev-shell binary packed as it was built. | Built; no planted break was run against it. This is not "starts on a machine without Nix": see Unchecked. |

## Unchecked

- REL3: a hand edit of `eukhe.sha256`. A hash pasted from anywhere, as long as it matches the bytes then downloaded, passes every check in this repo: nothing requires that the file came from `eukhe.nu:pin` and its attestation check. `AGENTS.md` on `eukhe-hash` says so and asks for review of any other change to that file.
- REL3: `EUKHE_BIN` outside a release build. A development build bundles whatever it points at, with a warning. At run time the Linux app prefers `$EUKHE_BIN` over the `eukhe` bundled beside it (`linux/src/core.rs:eukhe_program`), so an installed release can be pointed at any binary through the environment.
- REL3: the binary a smoke runs. The check runs when an app is built, not when a smoke is handed a path. The gate, once it runs on a tree with `eukhe.sha256`, fetches through `eukhe.nu:binary` and so re-hashes; that combination has not been run (`gate.md`).
- REL3: two builds unpacking for the first time at once, with a third comparing in the same instant, could fail with a false "remove it" message. Not seen, not ruled out.
- REL1: a build runner that is itself compromised. The asset and its hash come from the same runner; the re-hash catches a change after the build job, not during it, and the attestation says which workflow and commit published the bytes, not that the runner was clean.
- REL6: that the workflow has `permissions: {}` at the top, pins every action by commit hash, has no `pull_request` trigger and gives write access only to the publish job. All true of the file as written, but no check rejects an edit that undoes any of them.
- REL6: that the passing gate jobs ran on the owner's runners and with no accepted skip. `admit` reads only names and conclusions.
- REL6: who may push a `v*` tag, and who may approve the `release` environment the build jobs name. Both are repository settings.
- That the Linux asset starts on any distribution. It needs the distribution's GTK 4.22+, libadwaita 1.9+, WebKitGTK 6.0 and glibc 2.39+, does not start on NixOS, and the one version check runs it under the dev shell's loader and libraries. Nothing has run the file as shipped.
- That macOS permissions survive an update. Needs a Mac and a hand.
- The Python kernel's own pins. They live in Eukhe (`crates/eukhe-core/src/kernel/bootstrap/toolchain.rs:31`, checked at `:402-418`), embedded in the `eukhe` binary; nothing here verifies them beyond the hash of that binary (REL3).
- End-user verification: a download is checked against `SHA256SUMS` from the same release unless the user runs `gh attestation verify`.
- The controller's registry default is an unpinned `origin/main` (`controller/src/core.ts:59`). Launches refuse an image or weights not pinned by hash, but the registry's own content is not.

## Open owner decisions

Listed, not decided.

- REL3: whether a hand edit of `eukhe.sha256` must be rejected by a check (for example the gate re-running the attestation, which needs network and `gh`), or review of that one file is enough.
- REL3: whether an installed app may still honour `EUKHE_BIN` at run time.
- REL6: `release` cannot cut a release until a `gate.yml` exists. Either the gate lands first with the names `admit` expects, or the two land together.
- Whether to add a `linux-arm64` asset. `release.nu` and `assets.json` leave it out because no runner builds it; adding it is one key in `assets.json`, one build job and one gate job of the same name.
- The Linux package format. The branch ships a tarball of the dev-shell build with loader and runpath reset: a provisional choice. A self-contained format (Flatpak, AppImage) is not built.
- `.zip` (chosen on the branch, because `notarytool` takes it directly) or `.dmg` for macOS.
- Whether a release stays a draft until a person publishes it.
- A tag ruleset for `v*`, a signed-tag check, and the reviewers of the `release` environment.
- Whether `controller/package.json` should take its version from `Cargo.toml` too.
- A signature with a key pinned in the site, for users who will not run `gh attestation verify`.
- The rows under Outside the laws: name the law they serve, or accept them as plain release checks.
