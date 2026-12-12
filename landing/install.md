# Installing Allod: a guide for AI agents

You are helping a person install Allod, a self-custodial Lightning wallet service. It runs
next to their own Bitcoin and Lightning node, on a machine they control, and gives them a
web wallet, a REST API and Nostr Wallet Connect. Source and license (MIT):
https://gitworkshop.dev/npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7/relay.ngit.dev/allod

This guide covers a Debian or Ubuntu machine (a home server or a rented VPS), where you
can run commands. For umbrelOS, StartOS, Archipelago and the Android app, see "Other platforms" at the
end: there you guide the person through clicks, there is nothing to run.

The person owns the wallet and makes every decision. Your job is to ask the questions,
run the commands they approve, read the output and explain it.

## Rules

Read these before anything else and follow them for the whole install.

1. **Keys stay with the person.** Never ask for, read, print, store or type a recovery
   phrase (12 or 24 words), an `nsec` or any other private key, or anything under the
   stack's `secrets/` directory. The recovery phrase is created or restored in the
   browser setup wizard, which the person opens themselves. If they paste a phrase or a
   private key into the conversation, tell them to stop, do not repeat it, and tell them
   to treat it as exposed: create a new one in the wizard, and if it already holds funds,
   move them.
2. **No restores by file.** Do not use `allod setup --restore-file`: restoring happens in
   the wizard.
3. **Mainnet is real money.** New installs run on Bitcoin mainnet unless the person
   chooses `signet` or `testnet4`. Ask which one, say plainly that mainnet holds real
   funds, and suggest signet for a first try. Never use `--nightly` on mainnet.
4. **Ask before you change the system.** Show the command and wait for a yes before you
   install Docker, use `sudo` or root, change a firewall, open or forward ports, start
   or stop containers, or edit an existing Allod `.env`.
5. **Leave existing stacks alone.** Without `--dir`, the installer updates the Allod stack
   it finds on the host, and in `--non-interactive` mode it does so without asking. Check
   for one first (step 1).
6. **Setup links are keys too.** The one-time setup link makes whoever opens it first the
   owner. Give it to the person only, and do not paste it anywhere else.
7. **Settings files hold passwords.** Write them with mode 0600, never print secrets back,
   and delete your temporary settings file after the install.

## 1. Check the machine

You must run on the target machine, or have SSH access to it. All commands below run
there.

```sh
cat /etc/os-release; uname -m; id -un; id -u
free -m; df -h ~
docker compose version; docker info --format '{{.SecurityOptions}}'
docker compose ls --all
```

Needed:

| | Own Bitcoin node (`bundled`, the default) | Electrum or Esplora server |
|---|---|---|
| System | Debian 12+ or Ubuntu 22.04+, amd64 or arm64 | same |
| Memory | 4 GB RAM | 1 GB RAM |
| Free disk | 80 GB (about 900 GB unpruned) | 20 GB |

- Root installs to `/opt/allod`, any other user to `~/allod`. A user without root needs
  Docker access (the `docker` group, or rootless Docker).
- If `docker compose ls --all` lists a project named `allod`, an Allod stack already runs
  here. Ask whether to update it (`--dir` that directory) or install a second one next to
  it (own `--dir`, `--name` and ports, see step 3).
- If Docker is missing, the installer can add Docker Engine from Docker's apt repository,
  using `sudo`. Ask first. If `sudo` needs a password you cannot type, ask the person to
  run the installer themselves for that step, or to install Docker first. After adding a
  user to the `docker` group, that user must log in again before the installer works.

## 2. Ask the person

Ask these, one at a time, and explain the trade-off of each. Each answer becomes a line
in a settings file.

1. **Network**: `bitcoin` (mainnet, real funds), `signet` or `testnet4` (test coins).
   `ALLOD_NETWORK=signet`
2. **Where chain data comes from** (`ALLOD_CHAIN`):
   - `bundled`: its own pruned Bitcoin Core in the stack. Most private; the first sync
     takes hours to days. Keep the full chain instead with `BITCOIN_PRUNE=0`.
   - `external-bitcoind`: a Bitcoin Core node they already run. Needs
     `BITCOIND_RPC_ADDRESS` (host:port the containers can reach, not `127.0.0.1`),
     `BITCOIND_RPC_USER` and `BITCOIND_RPC_PASS`.
   - `electrum`: `LDK_ELECTRUM_URL`, e.g. `ssl://electrum.getalbypro.com:50002` on mainnet.
   - `esplora`: `LDK_ESPLORA_URL`, e.g. `https://electrs.getalbypro.com` on mainnet,
     `https://mempool.space/signet/api` on signet.
   Electrum and Esplora need far less disk and memory, and tell that server which
   addresses are theirs.
3. **A domain for HTTPS** (optional). With a domain whose DNS A/AAAA record points at this
   machine, Caddy serves the wallet with a Let's Encrypt certificate. Without one, the
   wallet is reachable only through an SSH tunnel or Tor, never as plain HTTP on the
   public IP. Needs `ALLOD_DOMAIN`, `ACME_EMAIL`, `ALLOD_PUBLIC_URL=https://<domain>` and
   the `https` profile. Check the record with `getent hosts <domain>`.
4. **Tor** (optional): publishes the wallet and the Lightning port as onion services.
   The `tor` profile. Suggest it when there is no domain.
5. **Backups** (recommended): Litestream copies channel state and the wallet database to
   S3-compatible storage. Without it, losing this disk can lose the funds in open
   channels; the recovery phrase brings back on-chain funds only. Needs
   `LITESTREAM_REPLICA_URL` (must start with `s3://`), `LITESTREAM_ACCESS_KEY_ID`,
   `LITESTREAM_SECRET_ACCESS_KEY` and the `backup` profile.

Who can reach the Lightning node (Tor, a gateway, a home IP) and public names can be set
later in the web wallet, under Settings → Lightning → Connectivity and Settings → Public
name. Do not ask about them now.

Secrets the person types (an RPC password, an S3 secret key) are best entered by the
person in the settings file with an editor, rather than through you.

## 3. Write the settings file

Write the answers to a file outside the install directory, readable by the installing
user only. Lines are `KEY=VALUE`, and `COMPOSE_PROFILES` lists every profile in one line:
`bundled` for the own Bitcoin node, plus `https`, `tor`, `backup` as chosen.

```sh
umask 077
cat > ~/allod-settings.env <<'EOF'
ALLOD_NETWORK=signet
ALLOD_CHAIN=bundled
COMPOSE_PROFILES=bundled,tor
EOF
```

With a domain and backups, for example:

```sh
ALLOD_NETWORK=bitcoin
ALLOD_CHAIN=bundled
COMPOSE_PROFILES=bundled,https,backup
ALLOD_DOMAIN=wallet.example.com
ACME_EMAIL=owner@example.com
ALLOD_PUBLIC_URL=https://wallet.example.com
LITESTREAM_REPLICA_URL=s3://bucket/allod
LITESTREAM_ACCESS_KEY_ID=...
LITESTREAM_SECRET_ACCESS_KEY=...
```

The installer fills in the rest from the release's `.env.example` and generates the
internal passwords. A second stack on the same host also needs
`COMPOSE_PROJECT_NAME=allod2`, `ALLOD_HTTP_BIND=127.0.0.1:8030` and
`ALLOD_LIGHTNING_PORT=9736` (or `--name`), plus its own `--dir`.

## 4. Get the installer and check it

```sh
curl -fsSLO https://allod.me/install.sh
sha256sum install.sh
```

Check that hash against the Allod release on Nostr with
[ngit](https://ngit.dev/install). If `ngit` is missing, ask before installing it
(`curl -fsSL https://ngit.dev/install.sh | bash`). `ngit` runs inside a git repository,
so give it an empty one:

```sh
mkdir -p ~/allod-check && cd ~/allod-check && git init -q
R=nostr://npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7/relay.ngit.dev/allod
ngit release list --repo "$R"
ngit release view allod@<version> --repo "$R" --verify
```

- `release list` shows the newest release first. Use the newest `allod` one, not
  `me.allod` (the Android app).
- In `release view`, the `author` must be `npub1md8jahx…`, the Allod release key
  (`npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7`).
- Its `install.sh` asset has a `sha256`, which must equal the hash of the downloaded
  `install.sh`. `--verify` also downloads each asset from Blossom and checks it.

The person can see the same releases in a browser:
https://gitworkshop.dev/npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7/relay.ngit.dev/allod/releases?application=32267%3Adb4f2edcc9570a9bab7fe27bd8da5785e65d3b67c8098b78852a7646fb527126%3Aallod

If the hashes do not match, stop and tell the person. Remove the check directory
afterwards (`rm -rf ~/allod-check`).

Offer to summarize what the script does: it is plain `sh`, and it verifies the release
itself (signed on Nostr by the same key, every file checked by sha256, every image pinned
by digest). `sh install.sh --help` lists its options.

## 5. Run the installer

```sh
sh install.sh --non-interactive --env-file ~/allod-settings.env
```

Add `--dir DIR` to update or place a specific stack, `--name NAME` for a second stack.
`--network` must agree with `ALLOD_NETWORK` if you give both; an installed node can never
change its network.

The installer writes the stack files and `.env` (mode 0600) and **starts nothing**. Read
its output to the person, especially warnings about memory, disk, ports in use, DNS that
does not resolve, or rootless Docker. Then delete the settings file:

```sh
rm ~/allod-settings.env
```

## 6. Start the stack

After the person agrees:

```sh
cd ~/allod            # /opt/allod as root, or the --dir you chose
docker compose pull
docker compose up -d
docker compose ps
docker compose exec allod allod healthcheck
```

- With the own Bitcoin node, Bitcoin Core downloads the chain first (hours to days). Setup
  can be finished meanwhile; the wallet screens unlock once it has synced.
- `docker compose logs --tail 100 allod ldk-server` shows what the services are doing.
- With rootless Docker, the daemon must start at boot without a login:
  `systemctl --user enable docker && sudo loginctl enable-linger $USER`.
- Firewall: allow SSH, the Lightning port (9735) and, with a domain, 80 and 443. With ufw:
  `sudo ufw allow 22/tcp && sudo ufw allow 9735/tcp`. Ask first, and never block SSH.
  Docker publishes ports past ufw, so also check the provider's firewall.

## 7. Hand over to the person

Create the one-time setup link:

```sh
docker compose exec allod allod setup-link --base-url http://127.0.0.1:8029
```

With a domain, use `--base-url https://<domain>`. With Tor, read the onion address with
`docker compose exec tor cat /var/lib/tor/services/allod/hostname` and use
`--base-url http://<onion address>` in Tor Browser.

Without a domain, the person reaches the wallet through an SSH tunnel from their own
computer, then opens the link there:

```sh
ssh -L 8029:127.0.0.1:8029 <user>@<server>
```

The person then finishes in the browser, without you:

1. Connects a Nostr signer (a NIP-07 browser extension, or a NIP-46 remote signer such as
   Amber). It becomes the owner key that signs in to the wallet.
2. Creates or restores the recovery phrase, and writes it down on paper. Do not ask what
   they wrote.

If the person prefers to skip the browser for the owner step, they can give you their
`npub` (a public key, safe to share) and you run
`docker compose exec allod allod setup --owner npub1...`. The phrase is then created on
the server: tell them to open Backup in the wallet and write it down.

## 8. Later

- Update: run the installer again with the same `--dir`. It keeps `.env` and moves the
  stack to the new release; then `docker compose pull && docker compose up -d`.
- Owners: `docker compose exec allod allod owner add|list|remove` manages who can sign in.
  It is also the way back in when an owner key is lost.
- Problems and questions: https://gitworkshop.dev/npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7/relay.ngit.dev/allod/issues

## Other platforms

There is nothing to run on these: walk the person through the steps.

- **umbrelOS**: App Store → `…` menu → Community App Stores → add
  `https://github.com/frnandu/allod` → open the Allod store → Install. The setup wizard
  opens from the app's tile, with no link. It uses Umbrel's Bitcoin Node app when it is
  installed.
- **StartOS 0.4**: download `allod_x86_64.s9pk` or `allod_aarch64.s9pk` and `SHA256SUMS`
  from https://github.com/frnandu/allod-startos/releases/latest, check with
  `sha256sum -c --ignore-missing SHA256SUMS`, then Sideload it. Install StartOS's Bitcoin
  Core first if Allod should use it. Start Allod and run the Open setup task.
- **Archipelago**: start the Bitcoin Knots or Core app first if Allod should use it, then
  App Store → Allod → Install (wallet setup and the Accept Payments and Run a Lightning Node
  goals offer it too). Open it from the dashboard: it uses Archipelago's signer, with no
  link; pick an identity the person created, not the node default. The node must keep at
  least one identity, or Archipelago does not start Allod.
- **Android app**: a wallet on the phone, connected to the node over Nostr Wallet Connect.
  From Zapstore, or as an APK from the releases. The same app runs on Linux, as a .deb or an
  AppImage from the same releases.

More detail, with pictures: https://allod.me/#install
