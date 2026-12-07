# Releases

Written before any code. Laws and row format: `README.md`. Every row serves L4 Provenance: every byte the app downloads or executes is verified against a hash committed in this repo. Every check here is PLANNED: no row is enforced yet, and no release code may land for a row before its check does. Release behavior that concerns no hash is under Outside the laws, without an id.

## Today

- No release, tag, workflow or hook exists. Each app is built locally (`macos/build.nu`, `linux/bundle.nu`) and signed ad hoc on macOS; the macOS version is `0.0.0` and the Cargo version `0.1.0`.
- `eukhe.nu:fetch` compares the Eukhe tarball with the `SHA256SUMS` of the same release, does not re-hash a cached binary, and `EUKHE_BIN` skips it. Nothing is committed.
- At launch the app runs `eukhe kernel install` when no kernel is present (`core/src/workspace/kernel.rs:kernel_install`); Eukhe fetches uv, CPython and the packages and checks each against sha256 pins embedded in its own binary.
- The controller's tailnet deploy installs an unverified binary from another organisation's latest release (`controller/src/tailnet.ts:37-44`).
- Eukhe's releases carry `SHA256SUMS`, `release.json` and a Sigstore build-provenance attestation, so `gh attestation verify <file> --repo gildrb/eukhe` works for the pinned binary. Its macOS binary is not Apple-signed.

## Owner decisions this rests on

Builds run on the owner's self-hosted Mac and Linux runners; publishing and attesting run on a GitHub-hosted runner. A Developer ID and a Mac exist. Open, for the owner: the Linux package format (a dev-shell build is not portable: its library paths point into `/nix/store`), and `.dmg` or `.zip` for macOS.

## Rows

| Id | A user can check that | Check (all PLANNED) | A wrong build that must fail it |
| --- | --- | --- | --- |
| REL1 | Every asset of a release is in its `SHA256SUMS` and `release.json` with its sha256, and `gh attestation verify <asset> --repo Students-of-Local/local-studio` passes for each one and for `release.json`. | Gate rule in the publish job: it re-hashes every uploaded artifact against the build job's own sums, and fails if any asset is missing from `release.json` or from the attestation subjects. | An artifact changed between build and publish; an asset uploaded but not listed. |
| REL3 | The bundled `eukhe` is the one whose hash is committed here: a build with any other bytes fails, whether freshly downloaded or already in the cache. | Gate rule `pin` (`gate.md` G3): `eukhe.sha256` holds the archive and binary hash per platform for the pinned tag; `eukhe.nu` re-hashes on every build; a release build refuses `EUKHE_BIN`. Changing `eukhe.sha256` requires a passing `gh attestation verify` on the bumping machine. | A tampered cached binary; a pin bump that relocks Cargo but not the hash; a release built with `EUKHE_BIN`. |
| REL4 | The app downloads nothing at run time that is not checked against a hash shipped inside it. Two downloads exist. The Python kernel is fetched by the bundled `eukhe` and checked by it against pins embedded in that binary, so REL3 covers it and this repo adds no check of its own. A controller deployed to another machine is the build the app carries, or one whose hash the app carries. | Type: the deploy takes a `Verified` binary value that only the hash check constructs. Smoke: a new boundary (deploy over ssh), so one planned smoke: a stub release serving a wrong binary must make the deploy fail before anything is installed. | Today's `curl` with no hash; a hash fetched from the same place as the binary. |
| REL6 | A release is only ever cut from a commit the full gate passed on both OSes, and only the publish job can write to the repository. | Gate rule in the release workflow: it refuses a ref with no passing gate result for that exact commit (`gate.md` G7); `permissions: {}` at the top, every action pinned by full commit hash, and no job on a self-hosted runner is reachable from a fork's pull request. | A tag on an ungated commit; an action pinned by tag; a workflow with a `pull_request` trigger. |

## Outside the laws

Planned release behavior that concerns no hash, so it serves no proposed law. The owner decides: name the law, or accept these as plain release checks. They had the ids REL2, REL5 and REL7, which are retired.

| A user can check that | Check (all PLANNED) | A wrong build that must fail it |
| --- | --- | --- |
| The download links never change: `/releases/latest/download/<name>` serves each OS under one fixed name per OS and architecture (`LocalStudio-macos-arm64.<fmt>`, `local-studio-linux-x64.<fmt>`, `local-studio-linux-arm64.<fmt>`), with no version in the name. | Type: `release.nu` builds names from one closed list of platforms; the publish job fails unless the uploaded set equals that list exactly. | A versioned or renamed asset; a platform silently dropped from a release. |
| The macOS app opens on a clean Mac with no Gatekeeper warning, and its system permissions survive an update. | Gate rule in `release.nu`: every Mach-O inside (the app, `eukhe`, the controller) is signed with the Developer ID and hardened runtime, the app is notarized and stapled, and `spctl -a -vv` and `xcrun stapler validate` pass, or the release fails. | An ad-hoc signed inner binary; a missing staple. That permissions survive an update needs a Mac and a hand: Unchecked. |
| The version the app shows is the release's version. | Gate rule in `release.nu`: one version source; the release fails unless the tag, the Cargo versions and the macOS `Info.plist` agree. | Today's `0.0.0` and `0.1.0`. |

## Unchecked

- The Python kernel's own pins. They live in Eukhe (`crates/eukhe-core/src/kernel/bootstrap/toolchain.rs:31`, checked at `:402-418`), embedded in the `eukhe` binary; nothing here verifies them beyond the hash of that binary (REL3).
- That the Linux package starts on a machine without Nix. It needs a clean VM of each target distribution.
- End-user verification: a download from localstudio.ai is checked against `SHA256SUMS` from the same release unless the user runs `gh attestation verify`. A signature with a key pinned in the site is the owner's call.
- The controller's registry default is an unpinned `origin/main` (`controller/src/core.ts:59`). Launches refuse an image or weights not pinned by hash, but the registry's own content is not.
