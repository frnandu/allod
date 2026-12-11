# Releasing Allod

The full server release, in order, with what went wrong before. Server and Android app
are released separately: different tags, versions and Nostr apps (see the end).

## 0. Before tagging

1. Write the notes: `just release-notes X.Y.Z` starts a `## X.Y.Z` section in
   `CHANGELOG.md` from the commit titles since the last tag. Rewrite them for people who
   run Allod (short bullets, newest section first). These notes go to the GitHub release,
   the Nostr release and umbrelOS; without a section, both releases get a bare commit list.
Remotes: `origin` is the canonical Nostr (Grasp) repository, `github` the GitHub mirror
where CI and the release workflow run. Older clones may still call them `nostr` and
`origin`; rename them (`git remote rename origin github && git remote rename nostr origin`).

2. Commit straight to `master`, `git push`, then `just sync-master`: it fast-forwards
   GitHub to the same commit (and stops if the two masters diverged). Every push to
   either one must also go to the other.
3. Pick the commit to tag: the current head of `github/master`, after its CI run passed
   `rust`, `web`, `deny` and `deploy-files`. `regtest` and `e2e-ui` take long; the owner
   does not hold a release for them (say that they were still running).
   - A push or a merged PR starts a new CI run and **cancels** the running one: "cancelled"
     is not "failed". Fetch, find the new head, and wait for its run instead.
   - `deny` can fail with no change of ours: a crate yanked on crates.io, or a new RustSec
     advisory. Local `cargo deny check` may still pass on a stale index. Read the job log
     (`gh api repos/frnandu/allod/actions/jobs/<id>/logs`, it works while the run is still
     going; `gh run view --log` does not), then `cargo update -p <crate>`.
   - Dependabot PRs touching `.github/workflows` need a look before merging:
     `dtolnay/rust-toolchain@<ref>` installs Rust `<ref>`, so a "bump" to a newer tag asks
     for a Rust that does not exist (it is in Dependabot's ignore list now). It stays equal
     to `rust-toolchain.toml`.

## 1. GitHub release (images, bundle)

```sh
git tag vX.Y.Z <commit>          # lightweight, like the earlier ones
git push github vX.Y.Z           # starts .github/workflows/release.yml
```

`git push origin vX.Y.Z` (old habit) sends the tag to Nostr instead: no workflow runs,
and nothing tells you. Do not push the tag to Nostr by hand: `publish-nostr.sh` does. The workflow builds the
images (unchanged ones are reused, so some digests stay the same), signs them, and
creates the GitHub release with the bundle, `install.sh` and the CHANGELOG notes. Wait
for it to finish before step 2.

## 2. Nostr release

Check first that the release tags agree on both remotes; they have diverged before
(Nostr's `v0.5.2` and `v0.5.3` pointed at an older commit, and the tag push failed):

```sh
git ls-remote origin 'refs/tags/v*'; git ls-remote github 'refs/tags/v*'
```

A Nostr tag that differs is fixed with `git push --force origin refs/tags/vX.Y.Z:…`, but
only after the owner agrees: it rewrites a published ref.

```sh
scripts/publish-nostr.sh X.Y.Z --yes
```

- It publishes the server only; the app has its own script (section "Android app").
- It takes a long time (every image goes to Blossom): run it in the background, log to a
  file, and **do not edit `scripts/publish-nostr.sh` while it runs**. Bash reads the
  script as it goes; an edit makes it fail at the end with a syntax error that is not
  in the file.
- Blossom servers out of quota (`HTTP 403 … storage quota exceeded`) are not fatal when
  the others store the blob.
- Notes need changing after publishing: `scripts/publish-nostr.sh X.Y.Z
  --skip-images --replace --yes` (the release keeps its files) and
  `gh release edit vX.Y.Z --notes-file <(scripts/release-notes.sh X.Y.Z)`.

## 3. umbrelOS package

umbrelOS offers an update only when `version` in `allod/umbrel-app.yml` changes.

1. Digests of the released images:
   `docker buildx imagetools inspect docker.io/allodme/<image>:X.Y.Z --format '{{json .Manifest.Digest}}'`
   for `allod`, `allod-bitcoind`, `allod-gossip`, `allod-ldk-server`, `allod-tor`,
   `allod-tunnel`.
2. `allod/docker-compose.yml`: every image to `:X.Y.Z@sha256:<digest>`.
3. `allod/umbrel-app.yml`: `version: "X.Y.Z"` and `releaseNotes` = the same bullets as
   `CHANGELOG.md` (CI's `deploy-files` fails otherwise: `scripts/release-notes.sh --check-umbrel`).
4. `docker compose -f allod/docker-compose.yml config -q` (warnings about unset `APP_*`
   variables are expected), commit `umbrel version X.Y.Z`, `git push && just sync-master`.

## 4. After the release

- The installer served at `https://allod.me/install.sh` follows only when
  `scripts/update-served-installer.sh` runs on the machine that serves it. That machine
  is production: ask the owner before running anything there, and check which folder the
  web server serves (`--dir`, default `~/allod-release`) before writing to it. Then check
  that `curl -fsSL https://allod.me/install.sh | sha256sum` is the release's `install.sh`.
- Appliance images (ISO, Raspberry Pi) are not built by a release: start the Appliance
  images workflow by hand when they are wanted.

## Android app

Own version (`android/version.properties`, `just android-version`), own notes
(`android/CHANGELOG.md`), own tag `android-vX.Y.Z`, published with
`scripts/publish-app.sh X.Y.Z` (`just publish-app X.Y.Z`): Android and the Linux desktop
packages in one release. Only when the owner asks for it.

On Nostr the two are separate NIP-82 apps: `allod` (server, display name "allod Node",
exactly so) and `me.allod` (Android, "Allod", the name Zapstore shows). A release has no
title of its own: it shows its app's name, so do not rename `me.allod`.
