# Allod for Archipelago

`manifest.yml` is Archipelago's app definition. The `Dockerfile` assembles one rootless
container from the `allod`, `allod-ldk-server`, `allod-gossip` and `allod-bitcoind` images of
one build. Nothing in Archipelago's own source has to change.

| File | What |
|---|---|
| `manifest.yml` | App definition; version and image are filled in per release |
| `Dockerfile`, `start.sh` | The image and its process supervisor |
| `nginx.conf`, `signer-rewrite.conf` | Serves the UI and Archipelago's NIP-07 provider |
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
- Pull requests build the image and run `scripts/archipelago-smoke.sh`, without pushing.

Both publishing runs sign the image with cosign and attach `archipelago-manifest`: the
manifest with the version and the image's digest, plus the icon. That is what an Archipelago
catalog submission needs. Their catalog must pin the digest and is signed by them.

## First setup

`ALLOD_ARCHIPELAGO_SETUP_PUBKEYS` holds the user identities of Archipelago's signer (not the
node's own key). One of them can claim first-run setup without a link: open Allod, choose the
identity, save the recovery phrase. Archipelago does not start the app while the node has no
user identity, **also after setup**, so keep at least one. Alternatively, a one-time link:

```sh
podman exec allod allod setup-link --base-url http://<node>:8199
```

Allod uses Archipelago's signer through `window.allodArchipelagoSigner`, so a browser extension
that replaces `window.nostr` (Alby, nos2x) does not get in the way. nginx adds it while serving
Archipelago's `nostr-provider.js` (`signer-rewrite.conf`), and makes the page use the same
signer frame inside the dashboard as in a tab. If an Archipelago update changes that script,
`start.sh` logs `ERROR archipelago signer`.

## Bitcoin

At first start Allod uses the running Bitcoin Core or Knots app if it answers, otherwise its
own pruned Bitcoin Core. The choice is kept in `/data/allod/archipelago-chain-source` and never
changes on its own; switch in Settings > Bitcoin. Start Core or Knots before installing Allod
to have it picked.

## Ports

- 8199: the UI, `auth: open`. NIP-98 API clients and Lightning addresses cannot pass
  Archipelago's login; Allod authenticates sensitive routes itself. Archipelago's gate removes
  Allod's `X-Frame-Options` and `frame-ancestors`, and an `open` port has no login in front.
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
