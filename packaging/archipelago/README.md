# Allod for Archipelago

`manifest.yml` is Archipelago's app definition. The `Dockerfile` assembles one rootless
container from the `allod`, `allod-ldk-server`, `allod-gossip` and `allod-bitcoind` images of
one build. Nothing in Archipelago's own source has to change.

| File | What |
|---|---|
| `manifest.yml` | App definition; version and image are filled in per release |
| `Dockerfile` | The image |
| `start.sh`, `run.sh` | The container's main program (always the image's own), and the process supervisor it starts, from the image or from an update |
| `nginx.conf`, `signer-rewrite.conf` | Serves the UI and Archipelago's NIP-07 provider |
| `tunnel.sh`, `Caddyfile` | Gateway tunnel (userspace WireGuard) and HTTPS for own domains |
| `sideload.sh` | Stages a locally built image on a test node |

## Wallet data

Everything lives in `/var/lib/archipelago/allod`: ledger, recovery phrase, channel state and
the chosen Bitcoin node. **Uninstalling the app in Archipelago deletes it** unless you choose
to keep the data. To load a new image, restart the app instead of reinstalling it. Never
restore old channel state while the original node still runs: that can lose funds.

## Images

- `nightly.yml` publishes `docker.io/allodme/allod-archipelago:nightly-<date>`, every night and
  when started by hand on any branch:
  `gh workflow run nightly.yml --ref <branch> -f arm64=true`
- `release.yml` (tag `v*`) publishes `:<version>` and `:latest`, amd64 and arm64.
- Both start the amd64 image with `scripts/archipelago-smoke.sh` before pushing anything. A
  failure stops the image; in a release it also stops the bundle and the GitHub release.
  Pull requests do not build it.

`scripts/publish-nostr.sh` also copies the image to Blossom, served as
`ncontainer.io/allod.me/allod-archipelago` by the same digest, and attaches
`allod-archipelago-manifest.yml` to the Nostr release. The manifest pulls from docker.io:
Archipelago refuses registries outside its own list (`TRUSTED_REGISTRIES` in its
`image_policy.rs`: `docker.io`, `ghcr.io`, `localhost` and its own).

Both publishing runs sign the image with cosign and attach `archipelago-manifest`: the
manifest with the version and the image's digest, plus the icon. That is what an Archipelago
catalog submission needs. Their catalog must pin the digest and is signed by them.

## Updates from the web UI

Allod can update itself without Archipelago's catalog: the version in Settings, or the notice
on every page → Update. It downloads the image of the signed Nostr release
(`allod-archipelago-manifest.yml` pins its digest), unpacks `/usr/local`, `/etc/caddy` and
`/etc/nginx` to `/data/releases` and starts those; the container stays. Archipelago keeps
showing the catalog's version, and does not review such a release: what vouches for it is the
Allod release key alone. When the catalog's image is as new, it runs again and the download
is deleted.

- The base image (libc, nginx, tor), `start.sh` and the container's settings do not change.
  When a release needs a new one of these, raise `ALLOD_SELF_UPDATE_RUNTIME` and the label
  `me.allod.self-update.needs` in the `Dockerfile` together: nodes then get it from the
  catalog only.
- New default settings of the image (`ENV`) do reach a node; what the manifest sets wins.
- There is no way back to an older version: its database is newer.
- `/data/releases` takes about 300 MB, twice that during an update. Backups can leave it out.
- `scripts/archipelago-update-test.sh <image>` tests all of this on regtest, with a throwaway
  release key. Run it when touching any of it; CI does not (it needs `nak`).

## First setup

`ALLOD_ARCHIPELAGO_SETUP_PUBKEYS` holds the user identities of Archipelago's signer (not the
node's own key). One of them can claim first-run setup without a link: open Allod, choose the
identity, choose the recovery phrase. Archipelago does not start the app while the node has no
user identity, **also after setup**, so keep at least one. Alternatively, a one-time link:

```sh
podman exec allod allod setup-link --base-url http://<node>:8199
```

### Recovery phrase from Archipelago's seed

An Archipelago release that supports it derives a 24-word BIP-39 phrase for Allod from its own
recovery phrase (HKDF-SHA256, label `archipelago/allod/bip39/v1`, like its ecash phrase) and
keeps it as `/var/lib/archipelago/secrets/allod-mnemonic`. The manifest passes it as the
optional secret `ALLOD_ARCHIPELAGO_MNEMONIC`; `run.sh` moves it to
`/data/allod/secrets/archipelago_mnemonic` (0600) and removes it from the environment before
any service starts. Setup then offers it first.

The same file can hold a random phrase: Archipelago 2.1.33 writes one when its dashboard sets
Allod up on a node without a saved seed. So Archipelago has to say where the words come from,
in `/var/lib/archipelago/secrets/allod-mnemonic-source` (optional secret
`ALLOD_ARCHIPELAGO_MNEMONIC_SOURCE`). It must write `node-seed` there only after checking that
the stored words are the ones its current recovery phrase derives, and remove the file otherwise.

- `node-seed`: "Use your Archipelago recovery phrase". Nothing new to write down, and restoring
  Archipelago from its words brings the same Lightning node and on-chain wallet back (channel
  funds still need the channel-state backup). Backup still shows the words, to open the
  on-chain funds in another wallet (BIP84).
- Missing or anything else: "Use the phrase Archipelago made for Allod". Setup shows the words
  and has the owner check a backup, and Backup says to keep them separately.

Allod never swaps the phrase of a node already set up: one set up with its own phrase keeps
it, and Backup says Archipelago's words do not restore it. An Archipelago release without the
secret leaves setup as before (create or restore a phrase).

Allod uses Archipelago's signer through `window.allodArchipelagoSigner`, so a browser extension
that replaces `window.nostr` (Alby, nos2x) does not get in the way. nginx adds it while serving
Archipelago's `nostr-provider.js` (`signer-rewrite.conf`), and makes the page use the same
signer frame inside the dashboard as in a tab. If an Archipelago update changes that script,
`run.sh` logs `ERROR archipelago signer`.

## Bitcoin

At first start Allod uses the running Bitcoin Core or Knots app if it answers, otherwise its
own pruned Bitcoin Core. The choice is kept in `/data/allod/archipelago-chain-source` and never
changes on its own; switch in Settings > Bitcoin. Start Core or Knots before installing Allod
to have it picked.

## Ports

- 8199: the UI, `auth: gated`: Archipelago's login comes first, then Allod's own sign-in. The
  gate passes Allod's `Authorization` header on. It removes `X-Frame-Options` and
  `frame-ancestors`, so do not turn the gate off for a wallet. REST API clients need an
  Archipelago app token; NWC is not affected. Tor runs inside the container (`images/tor/tor-entrypoint.sh`
  from the allod-tor image): the SOCKS proxy for onion peers, and the node's onion service
  while Settings > Lightning > Connectivity has Tor on. Its keys are in `/data/tor`. The web
  UI has no onion service of its own: Archipelago's login fronts it.
  Lightning addresses on an own domain are served through a gateway only: `tunnel.sh`
  connects out to it and Caddy ends TLS in the container, so no extra port is published.
- 9738: Lightning.

## Test on a node

```sh
just archipelago-image                                   # localhost/archy-allod:dev
scripts/archipelago-smoke.sh localhost/archy-allod:dev
packaging/archipelago/sideload.sh archipelago@<node>
```

Then **Apps > Sideload app**: id `allod`, image `localhost/archy-allod:dev`, title `Allod`,
ports `8199:8029`. Archipelago refuses unsigned registry images outside its catalog, so the
staged manifest builds a one-line image from the loaded one. Image-only sideload is not
enough: it has no data volume, second port or memory setting.

Before submitting to Archipelago, run `scripts/validate-app-manifest.sh` from their source and
test install, stop, start, restart, reboot, uninstall keeping data, reinstall and upgrade with
a nonempty wallet, the signer in a tab, in the dashboard and in their companion app, and both
Bitcoin choices.
