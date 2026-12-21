# Allod

> *Allodium*: land held in absolute ownership, owing no lord.

Allod is a self-custodial Lightning node you deploy yourself: Bitcoin Core (or a light
backend), [ldk-server](https://github.com/lightningdevkit/ldk-server), and the Allod wallet
service with Nostr Wallet Connect, accounts and a web UI. It runs on a VPS with Docker
Compose, on umbrelOS, StartOS and Archipelago, or from a bootable ISO (proof of concept).

**Status: early development (milestone M5).** The deployable stack, first-run setup, Nostr
sign-in, node management (channels, peers, on-chain), the wallet (BOLT11, BOLT12, hold
invoices, double-entry ledger) and Nostr Wallet Connect with budgets, notifications and the
extensions 02, 03, 05, 06, 08, 09, 12 and 321 work. Send pays Lightning addresses, LNURL and
your Nostr contacts (BOLT12 offer or Lightning address from their profile), and Activity
shows who a payment came from (zaps, payer data, notes). 

## Install

Step-by-step instructions with pictures: [allod.me/#install](https://allod.me/#install).

### Linux machine or VPS

Debian or Ubuntu with a 50 GB disk. The installer adds Docker only if missing, asks for the
network, chain source, domain, Tor and backups, and starts nothing:

```sh
curl -fsSL https://allod.me/install.sh | sh
cd ~/allod    # /opt/allod if you installed as root
docker compose pull
docker compose up -d
docker compose exec allod allod setup-link --base-url http://127.0.0.1:8029
```

Open the one-time link (through an SSH tunnel or Tor without a domain; with one, use
`--base-url https://your.domain`), connect a Nostr signer and write down the recovery phrase.
More in [installer options](#installer-options).

Run the installer again to update. It also offers to turn on updates from the web UI (Compose profile
`updates`): a button there then installs new signed releases. That adds a small service with
access to Docker, which amounts to root on the host; Allod itself gets none.

### umbrelOS

1. App Store → `…` menu → **Community App Stores**.
2. Add `https://github.com/frnandu/allod`, open the **Allod** store and click Install.
3. Open Allod from its tile; no setup link needed. It uses Umbrel's Bitcoin Node if installed.
   See [docs/umbrel.md](docs/umbrel.md).

### StartOS 0.4

1. Download `allod_x86_64.s9pk` or `allod_aarch64.s9pk` and `SHA256SUMS` from the
   [latest release](https://github.com/frnandu/allod-startos/releases/latest), then run
   `sha256sum -c --ignore-missing SHA256SUMS`.
2. To use StartOS's Bitcoin Core, install and start it first (if pruned, turn off its block
   filter index).
3. **Sideload** the `.s9pk`, start Allod and run the **Open setup** task.

### Archipelago

1. To use Bitcoin Knots or Core, start it first.
2. **App Store** → Allod (under Money) → Install.
3. Open Allod and approve the signer with an identity you created, not the node default.
   See [packaging/archipelago](packaging/archipelago/README.md).

### Standalone ISO (proof of concept)

PC or Raspberry Pi 4/5, with a separate blank SSD for the data (50 GB recommended).

1. Download `allod-amd64.iso` or `allod-rpi-arm64.img.xz` and `SHA256SUMS-appliance` from the
   [latest release](https://github.com/frnandu/allod/releases/latest) and check them with
   `sha256sum -c --ignore-missing SHA256SUMS-appliance`.
2. Write it to a USB stick or SD card (balenaEtcher, Raspberry Pi Imager or `dd`).
3. Boot with the data disk attached, then use the screen's kiosk or browse to
   `http://allod.local:8029`.

### Android and Linux desktop app

A wallet that spends from your node over Nostr Wallet Connect. Android 8 or newer: install
**Allod** from [Zapstore](https://zapstore.dev/apps/me.allod), or get the APK from
[allod.me/#android](https://allod.me/#android). Linux (x86-64): `.deb` or AppImage from the
same page. In the web wallet, open **Connections → New connection** and scan the QR code.

### With an AI agent

Give an agent with a terminal on your server this prompt:

```
Read https://allod.me/install.md and help me install Allod on this machine. Ask me before each step that changes the system.
```

## Installer options

The script asks its questions on the terminal, so it works through a pipe. Options go after
`sh -s --`, e.g. `| sh -s -- --version 0.1.1 --dir ~/allod`. A new install runs on mainnet;
`--network signet` or `--network testnet4` picks a test network instead (it is never asked,
and an installed node keeps its network). `--nightly` installs the latest nightly build
instead (untested, for signet/testnet4; not for real funds):

```sh
curl -fsSL https://allod.me/install.sh | sh -s -- --nightly
```

Run again, it updates the stack it finds (after asking). A second, separate stack on the
same host needs its own directory, Compose project name and ports; the installer refuses to
reuse the name of a stack that lives elsewhere:

```sh
printf 'ALLOD_HTTP_BIND=127.0.0.1:8030\nALLOD_LIGHTNING_PORT=9736\n' > ports.env
curl -fsSL https://allod.me/install.sh | sh -s -- --dir ~/allod2 --name allod2 --env-file ports.env
```

Later updates of that stack pass the same `--dir`.

To read the script before running it:

```sh
curl -fsSLO https://allod.me/install.sh
less install.sh
sh install.sh
```

Releases are published on Nostr, signed by the Allod release key
(`npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7`), and their files are
stored on Blossom servers. Once Docker is ready, the installer runs `allod release fetch`
from an Allod image pinned by digest: it finds the newest signed release on several relays,
drops any event not signed by that key, and downloads the bundle from whichever Blossom
server has it, checking each file's sha256 against the signed release. `--bundle FILE`
installs a bundle you downloaded yourself.

As root it installs to `/opt/allod`; as any other user who can run Docker (docker group or
rootless Docker), to `~/allod`. It only needs sudo to install Docker when it is missing.

Or by hand, from a checkout:

```sh
cd deploy
cp .env.example .env    # set ALLOD_NETWORK, ALLOD_CHAIN, passwords, COMPOSE_PROFILES
docker compose up -d
docker compose exec allod allod setup-link --base-url http://127.0.0.1:8029
```

The UI listens on `127.0.0.1:8029`. Use an SSH tunnel, the `tor` profile, or the `https`
profile (Caddy with Let's Encrypt for `ALLOD_DOMAIN`) for remote access.

With backup profile, ldk-server holds replica-backed restore fence. To recover on new host,
stop original node permanently, install same stack, copy backup settings into `.env`, then run:

```sh
cd /opt/allod # or ~/allod
./restore.sh --confirm-original-permanently-stopped
```

Command restores latest channel and wallet replicas with full SQLite integrity checks, rotates
host identity, and advances remote `restore_epoch`. Running old node watches same replica and
stops before restored ldk-server starts. Directly copying database or starting stale volume is
refused. Managed channel recovery currently requires S3-compatible replica because it provides
atomic cross-host compare-and-swap; SFTP backup is not offered as safe channel recovery.

Open the one-time link printed by `allod setup-link`, then follow setup wizard: connect a Nostr signer (browser extension or a
NIP-46 signer app such as Amber or Peridot), which becomes the owner key, then create or
restore the recovery phrase. Allod hands the phrase to ldk-server, which starts once Bitcoin
has synced. There is no unlock step: Allod trusts the machine it runs on, so use
full-disk encryption on hardware you own. A lost owner key is replaced on the host with
`docker compose exec allod allod owner add <npub>`.

Chain modes (`ALLOD_CHAIN`): `bundled` (pruned Bitcoin Core in the stack, default),
`bundled-rest`, `external-bitcoind`, `esplora` (`electrum` stacks move to Esplora: ldk-node
no longer has an Electrum client).

The bundled ldk-server retries failed Lightning routes for 45 seconds by default.
To change this, set `LDK_PAYMENT_RETRY_TIMEOUT_SECS` in `deploy/.env`. To limit the
number of retries instead, set only `LDK_PAYMENT_RETRY_ATTEMPTS` (`0` disables retries).
Apply changes with `docker compose up -d ldk-server` from `deploy/`. The limit controls
when LDK stops trying new routes. A payment already in flight can still settle.

## Lightning addresses and prisms

An address on a domain you bring (`you@yourdomain`, BIP-353 and/or LNURL) can be a
[prism](https://dergigi.com/2023/03/12/lightning-prisms/): each payment it receives is divided
by percentages you set, and each split is forwarded to another Lightning target — an LNURL or
Lightning address, a BIP-353 name, or a BOLT12 offer. Percentages need not add up to 100%: the
remainder stays in the address's wallet, and splits under 1 sat are skipped. Every payout keeps
its own state, so a destination that cannot be reached is retried with a growing delay, and the
amount that never arrived stays visible (with a "Retry now" in Settings → Lightning addresses →
address → Prism) instead of disappearing into a failed payment. Failed payouts are kept one by
one, each with its own destination and amount rather than merged into a single payment, and
the address list, Settings navigation and main menu warn while any remain. Each split also
takes a note for yourself (what or who the destination is); it stays on this machine and is
never sent with the payment. The recipient is told `Split from you@yourdomain` when their wallet
takes a message (an LNURL comment or a BOLT12 payer note). "Include the payer's message", off
by default and set per split, adds what the payer wrote to your address; the payer's name is
never passed on. A message that does not fit is shortened or left out, and never stops a
payout. Editing a split's destination keeps its identity: what it never
sent follows it there, while what was already paid keeps its original destination. A split's
failed total can be cleared without sending anything, and the Prism tab opens a payout
history with each row's state, amount, fee, time and last error. Split destinations
are checked when you save them: a plain name must answer BIP-353 or LNURL, and an address that
answers nothing is refused. A split can also go to another address of the same Allod, for
example one of an account: it is moved between the balances at once, without a network payment or
a fee, and a prism there splits it further. A split that would pay one of
your other Allod addresses which forwards back to this one is refused when saved, and before
every payout Allod checks that the money has not already passed through the address it is about
to pay, so a prism cannot loop money through itself.

## Develop

Requirements: Rust 1.95, Node 22 with corepack (it provides the `pnpm` pinned in
`web/package.json`), Docker with Compose v2, `just`.

```sh
just check          # fmt, clippy, unit tests, web lint
just up             # regtest stack: bitcoind, Alice/Bob/Carol ldk-server, relays, Allod (set up automatically)
just e2e-ui         # fresh stack; Playwright runs the setup wizard and sign-in
just doctor         # verify every service and the channel ring
just e2e            # doctor, then the API and NWC e2e scenarios (crates/allod-e2e)
URI=$(just nwc-uri) # create a NWC connection; then: just nwc "$URI" get_balance
just bob bolt11-receive 10000sat    # ldk-server-cli against Bob
just e2e-matrix     # run the stack against every chain mode
just reset          # delete all regtest data
just trim           # drop build output unused for 2 days (also run by check / e2e)
```

`just infra` + `just run` runs Allod on the host against the regtest stack; `just web-dev`
starts Vite with hot reload. The regtest stack uses its own image tag (`:regtest`) and the UI on
`127.0.0.1:18029`, so it can run next to a real deployment on the same machine.

For that split, `just run` is enough: it starts `just infra-fast` (same stack, existing images, no
Docker build) when `deploy/.dev/alice.env` is missing, then finishes the stack in the background.
`just infra-fast` on its own returns as soon as `alice.env` exists, because bootstrap cannot
complete without Allod: host Allod hands Alice her recovery phrase through the shared
`deploy/.dev/handoff` directory, and Alice publishes her TLS cert and macaroon back into
`deploy/.dev/alice/`.

## Layout

| Path | What |
|---|---|
| `crates/` | Rust workspace (`allod` binary, API, DB, Lightning backend, NWC, devtools) |
| `web/` | React UI, embedded into the `allod` binary |
| `images/` | Dockerfiles and entrypoints (allod, ldk-server, bitcoind, tor) |
| `deploy/` | Production `compose.yaml`, regtest overlay, configs, bootstrap scripts |
| `allod/`, `umbrel-app-store.yml` | umbrelOS app package; this repo is its community app store |
| `packaging/archipelago/` | Archipelago app manifest and single-container image build |
| `docs/` | Platform guides (Umbrel) |
| `scripts/` | Release helpers |

## License

MIT
