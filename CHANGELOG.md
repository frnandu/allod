# Allod: changes

Each server release has a `## <version>` section (e.g. `## 0.5.3`), newest first: short
bullets for the people running Allod. `scripts/release-notes.sh` reads it for the Nostr
release (`scripts/publish-nostr.sh`), the GitHub release and umbrelOS: `releaseNotes` in
`allod/umbrel-app.yml` must hold the same bullets (CI checks it). Start a section with
`just release-notes <version>`, which lists the commits since the last release to edit.
The Android app has its own versions and changes: `android/CHANGELOG.md`.

## 0.8.4

- Your own Bitcoin Core node can use an RPC token instead of user and password (for nodes
  such as rbitcoin)
- Node page shows fee estimates from your Esplora server
- Updating from the web UI on Docker Compose shows how far it is, from the next update on
- "What's new" and the changelog offer a donation to Allod (mainnet only)
- This update restarts the Lightning node

## 0.8.3

- New: a notice names a newer Allod release, "What's new" lists the changes after an
  update, and Settings has the changelog of all versions
- New: update from the web UI on Docker Compose (optional `updates` service, which the
  installer offers) and on Archipelago
- Node page shows details of your own Bitcoin Core node or Esplora server when Lightning
  uses one
- Fix: payments and other calls no longer fail when the Lightning node is busy
- LDK Node and LDK versions on the Node page link to their releases
- This update restarts the Lightning node; later ones only when it changed

## 0.8.2

- Archipelago: setup uses the 24-word phrase Archipelago derives from its own recovery
  phrase (Archipelago 2.1.33 and later), and Backup says whether those words restore the
  wallet. Channel funds still need the channel backup

## 0.8.1

- Network map checks channels block by block instead of scanning bitcoind's UTXO set every
  30 minutes: far less CPU. A full scan now runs once a day
- Security: a connection can only create connections with permissions it holds itself
  (`RESTRICTED` otherwise)
- Security: bundled bitcoind on mainnet refuses the placeholder RPC passwords of
  `.env.example`; replace `change-me` in `.env` before updating
- Prisms pay splits in whole sats, tell recipients where the split came from, and settle
  splits to your own addresses inside the node
- Fiat amounts use each currency's own symbol and side, or its code (Settings → Display)
- Send shows the most a balance can send and accepts 0 as the fee limit
- Hold invoices last 144 blocks, long enough to hold a payment
- Accounts show a settled payment as one statement line
- Sign-in remembers a paired remote signer after signing out
- Rented gateways wait for a public IPv4 before setup
- Zaps naming the recipient's key work again
- High priority on-chain fee stays above the slower estimates

## 0.8.0

- Use a rented gateway as a personal WireGuard VPN for phones, computers and routers;
  Settings → VPN gives each device its own QR code or configuration file
- Main wallet shows a configurable Bitcoin clock with price, block height and sats per
  dollar (Moscow time); choose its values and rotation speed in Settings → Display
- Main's spendable balance excludes funds in opening channels and channel reserves; NWC
  reports the same spendable amount
- Outgoing Lightning payments retry alternate routes for up to 45 seconds, and Activity
  shows the fee paid as a percentage
- Buying inbound liquidity shows the channel opened for each Magma order and no longer
  marks an order open before its channel is confirmed
- Node → Channels confirms before disconnecting a peer and shows cooperative closes
  correctly
- Settings can reveal saved provider login credentials when needed
- High priority on-chain fees use the next block's projected minimum fee rate when
  available
- umbrelOS: fix gateway route directory permissions

## 0.7.2

- A settled hold invoice is credited only with what the node actually received, never on the
  settle call alone
- One outgoing payment per BOLT11 payment hash: a second invoice for the same hash is refused
  while the first is pending or paid, so its reserve cannot be released early
- Node → Channels: a switch sizes each channel's bar by its capacity
- Tor no longer stays running after its service script exits, which could keep the onion
  service from coming back
- Archipelago: gateway tunnel and HTTPS for your own domains
- Archipelago: Tor for Lightning connectivity (onion service and onion peers)

## 0.7.1

- umbrelOS: after the owner replaces Umbrel's Bitcoin app with the other one on the same
  network, Allod uses the new app's node instead of losing its connection to Bitcoin

## 0.7.0

- Receiving no longer fails for lack of inbound: an invoice your channels cannot take goes
  through the cheapest just-in-time LSP on its own, within the fee limit set in Settings →
  Lightning → Liquidity; BOLT12 offers open such channels too
- Buy inbound liquidity at Amboss Magma (mainnet) from Settings → Lightning → Liquidity,
  Node → Channels or Receive
- Node → Channels redrawn: one balance bar per channel with reserves shown, and routing fees
  in its details
- An account can hold several connections, each with its own budget; isolated connections
  become accounts, with no money moved
- Pictures for connections (the app's icon) and accounts (uploaded or from a link), kept on
  the node
- Link an account to the Nostr profile of the person it is for: their picture, their name in
  Activity, and a free top-up instead of a payment when Send pays them
- Activity shows each payment's account and connection; Connections can be filtered by
  account
- New connection form redone, with a QR code phones scan more easily; a phone icon in the
  top bar links to the Android app
- Electrum is no longer a chain source: a node set to Electrum moves to Esplora
- The Lightning node starts while bitcoind is busy (background validation after a fast
  sync), through a chain proxy in the ldk-server image
- The gossip sidecar uses about half the memory

## 0.6.0

- Rent a gateway at Sovereign Hybrid Compute; a gateway's invoice can be paid from another
  wallet when Main is short
- Own Lightning addresses can pay into another wallet over NWC, zaps included
- Settings → Display: light/dark mode, BIP 177 unit (₿21,000), averaged fiat rates
- Recovery phrase as a SeedQR, and a watch-only export of the on-chain wallet
- New recovery phrases mix browser entropy (and optional dice or coins) with the server's
- Removing a domain keeps DNS records that were there before Allod
- Gateway tunnels work behind rootless Docker and on Ubuntu 25.04+

## 0.5.3

- Gateways bought at LNVPS: a failed setup step is retried by itself, with a countdown,
  and each step shows its progress and usual duration
- A new gateway server waits for its first-boot updates instead of failing setup
- Only a gateway whose tunnel is up can be chosen for a domain or for Lightning
- Changing Lightning settings restarts the node reliably on umbrelOS
- The node no longer waits for the gossip sidecar while Bitcoin is still syncing
