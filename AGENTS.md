# Allod — orientation for agents

Allod is a self-custodial Lightning wallet service written in Rust. It runs next to an
[ldk-server](https://github.com/lightningdevkit/ldk-server) node and gives its owner a web UI,
a REST API, and Nostr Wallet Connect. License: MIT.

## What it does

- **Node**: manages the ldk-server node it deploys with (start/stop, channels, peers, on-chain
  funds, message signing, node graph), and reads sync progress from bitcoind. The Node page
  stacks the layers top down: Allod (connections, accounts, Lightning addresses, ledger check,
  prism failures, and from `GET /api/allod/status` NWC relay connections, 24 h payments, held
  hold invoices, push devices, database size and Litestream), the Lightning node, then the Bitcoin node (`GET /api/node/bitcoind`: Bitcoin Core's
  version, tip, peers, mempool, disk, warnings, fee estimates and, after a fast sync, background
  validation). Chain and mempool are asked apart: background validation can hold bitcoind's
  chain lock for minutes, so the chain figures may be old while the mempool and fees stay
  current. ldk-server reaches bitcoind through `allod-chain-proxy` (`crates/allod-chain-proxy`,
  inside the ldk-server image, started by `ldk-entrypoint.sh`; `LDK_CHAIN_PROXY=false`
  bypasses it): it answers ldk-node's chain calls (tip, headers, blocks, `getnetworkinfo`)
  from what bitcoind last said, fetched with patience, so ldk-node's 10 s tip deadline at
  startup is met even when bitcoind takes minutes; fees, mempool and broadcasts pass
  through. A tip bitcoind has not confirmed for 20 min is not shown. The tip stays live without that lock: from the bundled bitcoind's log
  (`sync-status.json`) or bitcoind's ZMQ `sequence` feed (found with `getzmqnotifications`;
  Umbrel and StartOS publish it), else from ldk-server. Each of the three cards starts folded to
  its badge and a few figures (plus what needs attention); open/closed is remembered per browser.
- **Bitcoin Core with an RPC token**: Settings → Bitcoin → "Your own Bitcoin Core node" can
  switch from user/password to a hex token (`rpc_auth: "token"`, `rpc_token` in
  `chain-source.json`), for nodes such as rbitcoin that take `Authorization: Bearer`. ldk-node
  only does Basic auth, so ldk-server reaches such a node through `allod-chain-proxy`
  (`CHAIN_PROXY_RPC_BEARER=1`, set by `ldk-entrypoint.sh`; refused with `LDK_CHAIN_PROXY=false`);
  Allod's own status queries use `BitcoindRpc::authorize`.
- **Chain source** (Settings → Bitcoin, `allod-core/src/chain_source.rs`): Allod writes
  `{handoff}/chain-source.json`, ldk-server's entrypoint applies it. A Bitcoin Core node (RPC
  user and password, or a token, which needs `allod-chain-proxy`) must answer before it is
  saved; an unusable one is refused with the reason and the node keeps its source. While the
  node cannot start with a source, the entrypoint says why in `chain-source.problem.json`
  (`ldk-chain-problem.sh`) and the page shows it. The gossip sidecar checks channels against
  the same node: Allod keeps the address and sign-in in `{ALLOD_GOSSIP_DIR}/bitcoind.json`, a
  volume of its own (the sidecar talks to unknown peers, and the handoff volume has the
  macaroon), and `allod-gossip` starts itself again when it changes. On Archipelago it reads
  `chain-source.json` directly: one container. A node without `scantxoutset` (rbitcoin, or
  one whose `rpcwhitelist` leaves it out) is checked channel by channel, funding block then
  `gettxout` (`allod-gossip/src/walk.rs`), once; after that new blocks keep it current.
- **Wallet**: pays and receives BOLT11 and BOLT12 (offers, `pay` to an offer), hold invoices,
  on-chain sends/receives, and transfers between accounts. Send also resolves Lightning
  addresses, LNURL-pay, and Nostr contacts (BOLT12 offer, NIP-B1/kind 10133/profile payment
  targets). Activity records the payer (zaps, payer data, comments). Paying a contact (picked
  by name, or the one a pasted address or offer belongs to) can be sent as a zap: NIP-57 for a
  Lightning address/LNURL that allows Nostr, NIP-B1 (draft, nips#2421: kind 9737 intent, payer
  note, payer proof, kind 9736) for an offer the contact announced in kind 10058. The browser
  signs with the owner's signer; anonymous zaps use a throwaway key derived from the zap key
  and the zap's random id. Allod publishes anonymous BOLT12 zaps itself; public ones need a
  second signature after payment (Send, or Activity → the payment → Publish zap).
- **Display**: Settings → Display has tabs Fiat currency, Bitcoin unit and Mode. The unit is
  `sats` ("21,000 sats") or `bip177` ("₿21,000"), kept on the node as
  `display.bitcoin_unit` in `config` (`bitcoin_unit` in `/api/settings`) so every browser
  and push notification (`unit` in the payload) agrees. The web UI writes every amount
  through `web/src/lib/format.ts` (`satAmount`, `msatAmount`, `unitLabel`, `unitWord`, or
  `<Amount>`); never append a literal "sats". Mode (system, light, dark) is per browser
  (`allod.mode` in localStorage, `web/src/lib/mode.ts`); "theme" is kept for colour themes.
  Fiat amounts carry the currency's symbol ("$100", "100 zł") or its code ("USD 100",
  "100 PLN"), kept on the node as `display.fiat_format` (`fiat_format` in `/api/settings`:
  `symbol`, the default, or `code`). Each currency's sign, side and spacing come from the
  table in `web/src/lib/currency.ts`, not from the browser's language (only the euro, and
  the Canadian dollar and Swiss franc in French, follow it); write fiat through `fiat` or
  `money` in `format.ts`, never with a literal "$". The wallet app has the same table
  (`CurrencySigns.kt`; a test compares the two) and its own setting on the phone.
  There the euro's side follows the SIM card's country, then the phone's region.
  Fiat rates have no source to pick: the node asks Yadio, CoinGecko and blockchain.info
  (`allod-core/src/fiat.rs`) and uses the average of those that quote the currency
  (`GET /api/fiat/rate` lists each one's price); a source that fails is left out for a
  minute. The currency list is every currency any source offers.
- **Watch-only export**: Settings → Bitcoin → Watch-only wallet gives the on-chain wallet's
  account key (`[fingerprint/84h/0h/0h]zpub…`, for Dove), its descriptor
  (`wpkh(…/<0;1>/*)#checksum`, for Sparrow) and first receive address, from
  `GET /api/onchain/watch-only` (owner only, audited; `allod-keys/src/watch.rs`). The
  network comes from `ALLOD_NETWORK`, else ldk-server: never guessed, since the coin type
  depends on it. Only on-chain coins; channel funds need the node.
- **Android app link**: the header's phone icon (and one on Connections) opens a dialog
  that shows the app (the website's drawn phones, `web/src/components/AppPhones.tsx`) with
  its Zapstore page and the APK of the newest `me.allod` release; QR codes for both sit
  behind a fold. The icon can be taken out of the top bar from the dialog
  (`allod.mobile-app.hidden` in localStorage). The node reads the release from Nostr only
  when the dialog opens (`GET /api/mobile-app`, `crates/allod-api/src/routes/mobile.rs`):
  events signed by the release key on the relays `publish-app.sh` writes to, kept 6 h (a
  failure 5 min); with no answer the dialog points at allod.me's install steps.
- **Versions and updates** (`allod-core/src/self_update.rs`, `GET /api/update`): the node
  reads Allod's releases from Nostr (kind 30063 signed by the release key, `release.rs`),
  only when an owner opens the web UI, and keeps the answer an hour. A notice on every page
  names a newer version (closing it is per browser, `allod.update.dismissed`), and after an
  update "What's new" shows the changes since the version the owner saw last
  (`update.seen_version` in `config`; set at setup, so a new node shows nothing). Below it
  and below the changelog, on mainnet, "Support Allod" (`web/src/components/SupportAllod.tsx`,
  amounts as in the wallet app, or a custom one) opens Send filled in through router state, never the URL. The version
  in Settings and on the Allod card opens the changelog of all versions
  (`web/src/components/Updates.tsx`). Nightly builds have no order: they show the changelog,
  never a newer version. Two platforms can install one from there (`can_install`). With Docker
  Compose it is the `updater` service (`deploy/updater.sh`, Compose profile `updates`; the
  installer asks before turning it on, since the service can use Docker, which is root on the
  host). Allod gets no such access: it writes a version to the `update-request` volume,
  read-only there, and reads `update-status`, read-only here. For a newer `X.Y.Z` the service
  has the running Allod image fetch that release's signed `install.sh`, runs it, then
  `docker compose pull` and `up -d`, in a container of its own that outlives the stack's; a
  failure before `up` puts the old files back. While payments are in flight
  (`Wallet::in_flight`: held hold invoices, payments being sent; ldk-server does not list
  routed HTLCs) Allod adds `keep` to the request: once the new files are in place the service
  compares Compose's config hash of `ldk-server` with its container's, and stops if the node
  would restart, until the owner ticks "Update anyway" (`anyway`). Archipelago always
  restarts it, so there the server refuses at once (`PAYMENTS_IN_FLIGHT`). Test: `deploy/test-updater.sh`. On
  Archipelago Allod owns one container and has no way to replace it, so the release's
  programs (`/usr/local`, `/etc/caddy`, `/etc/nginx` of its image) are unpacked to
  `/data/releases` and started instead of the image's. `POST /api/update` takes the owner's
  fresh signature on both. On Archipelago every service can write to `/data`, so at every
  start the image's own `allod self-update exec` (`packaging/archipelago/start.sh`) checks all of it again, from
  the release key down to each file, and puts back what differs; what cannot be checked is
  not started. Only forward (an older Allod refuses a newer database), never automatic, and
  a release that needs a newer base image (label `me.allod.self-update.needs` above
  `ALLOD_SELF_UPDATE_RUNTIME`) is left to Archipelago's catalog. Everywhere else the dialog
  says how that platform updates Allod.
- **Prisms**: an own Lightning address can forward a share of every payment it receives to
  other Lightning targets (LNURL, a Lightning address, a BIP-353 name or a BOLT12 offer).
  Percentages need not add up to 100%: the rest stays in the address's wallet. A share is
  rounded down to whole sats (many LNURL services refuse msat fractions). Each payout's
  state is kept (migration `0020`), so a split that could not be sent is retried with backoff
  and the amount that never arrived stays visible. Failed payouts stay separate, each with its
  own destination and amount; they are never merged into one payment. While any remain, the
  address row, Settings navigation and main menu show a warning. A split can carry a note for
  the owner — what or who the destination is — which is never sent and is kept when the splits
  are saved again. The recipient gets `Split from <address>` as LNURL comment or BOLT12 payer
  note (`allod-core/src/wallet/payout.rs`), with the payer's message only where the owner
  turned that on for the split (`include_message`, migration `0038`, off by default; never the
  payer's name or the percentage). The text is cut or dropped to fit, and never fails a
  payout. A split keeps its identity when edited, so pointing it at a new destination
  moves what it never sent (pending or failed sats) there; paid history keeps its original
  destination. The owner can clear a split's failed total (it is marked canceled, never paid),
  and `GET /api/addresses/{id}/prism/payouts` lists every payout newest first, one page at a
  time, for the history shown in the Prism tab. A split to one of Allod's own addresses is a
  ledger transfer (`Wallet::pay_own_address`: no lookup, invoice or fee, also within one
  balance) whose receiving side names the address, so a prism there splits it in turn; an
  external name that turns out to be our own offer or invoice is settled internally too. A
  split may not pay an own address that forwards back to the prism (checked when saving and
  again before every payout), and no payout pays an address its money already passed through
  (`payout::refuse_loop` follows the internal payments back, under the ledger lock), so a
  prism cannot loop money through itself, whatever names hide it. A destination is checked when
  the splits are saved (BIP-353 record, LNURL endpoint, offer syntax); one that answers
  nothing is refused rather than failing on every payment.
- **Nostr Wallet Connect (NIP-47)**: full method set — `get_info`, `get_balance`, `get_budget`,
  `pay_invoice`, `multi_pay_invoice`, `pay`, `make_invoice`, `make_hold_invoice`,
  `settle_hold_invoice`, `cancel_hold_invoice`, `receive`, `make_offer`, `lookup_invoice`,
  `lookup_payment`, `list_transactions`, `sign_message`, `create_connection`,
  `register_push`/`unregister_push` — plus NWC extensions 02, 03, 05, 06, 08, 09, 12 and 321.
  Keysend (`pay_keysend`, NWC-04) is deliberately unsupported.
  Connection links carry `lud16` (the wallet's oldest verified address that answers LNURL),
  and `get_info` lists every verified name of the connection's wallet (an account's own, else
  Main's) in `metadata.lightning_addresses` (`{address, lnurl, bip353}`), only for
  connections that can receive; an empty list means none.
  NWC-08 (an app brings its own key): the confirmation page is `/connections/new?pubkey=…`,
  also reached by pasting a `nostr+walletauth://` link on New connection. Such a connection
  gets exactly the methods and notification types it asked for (`apps.methods`,
  `apps.notification_types`, migration `0023`), not everything its permissions cover, until
  the owner edits its permissions. Its info event names the app (`p`), repeats its `state`
  and lists Allod's relays, and goes once to the relays of the request.
  A wallet app (Allod for Android, like Alby Go) serves such links with `create_connection`
  plus optional `state` and `relays`: the connection then gets exactly the requested
  methods and types, and the info event carries the `state` to those relays.
  It also serves NWC-07 `nostrnwc://connect` links: it makes the key itself, calls
  `create_connection` without `state`, and returns the whole link to the app's `callback`.
  The app's `icon` (from the confirmation page, or `create_connection`'s `icon` /
  `metadata.icon`, where Allod for Android puts it) is fetched once by Allod and kept as a
  file (`icon`, with the app's URL in `icon_from`, migration `0034`); the browser never
  loads it from the app's site, which would learn the owner's IP whenever a list is shown
  and could swap the picture after approval. The fetch (`apps::fetch_image`) takes public
  https hosts only, checked again on connect and after each of at most two redirects, no
  proxy, 5 s, at most 512 KiB, PNG/JPEG/WebP/GIF by their bytes (no SVG). One that fails
  is left out, never refusing the connection. The confirmation page shows it through
  `POST /api/apps/icon-preview` (a `data:` URL). The connection page says when the app
  chose the picture and lets the owner replace or remove it.
- **Lightning connectivity**: Settings → Lightning → Connectivity decides who can open
  connections to the node: Tor on/off, plus one internet path — none, a gateway's IPv4
  (home IP hidden) or the home IP (router port forward). Both off is private (ldk-server
  listens on loopback, announces nothing). Stored as `lightning.connectivity` in `config`;
  the first pass saves a starting choice (the older `lightning.gateway` as gateway mode,
  else `ALLOD_ANNOUNCE_ADDRESSES` as home IP plus Tor for an onion, else private), so the
  UI always shows the option in use. The `tunnel` and `tor-proxy` services always run, so
  every option works on Compose without profiles, and on Umbrel (`allod/docker-compose.yml`). Allod writes
  `{handoff}/lightning-announce.json` (`addresses` replace `LDK_ANNOUNCE`; `listen`:
  `loopback`, `internal` = 9735 inside the stack only, `all` = also `LDK_HOST_LISTEN`, the
  container port behind the published host port), `{tunnel_dir}/lightning` +
  `routes/<tunnel id>.lightning` (gateways poll it every minute), and `{tor_dir}/lightning`
  (tor-proxy adds the onion service on SIGHUP and writes `lightning.onion` back over the
  shared `tor-control` volume). Allod probes each path like a peer (onion through
  `ALLOD_TOR_PROXY`) and shows the result on Node → Overview. Outbound connections to
  clearnet peers still leave from the home IP.
- **Liquidity (LSPS2)**: Settings → Lightning → Liquidity turns just-in-time receive channels
  on or off, picks the LSPs and whether their channels are accepted 0-conf. Several LSPs can
  be ticked: ldk-node asks each for an offer and takes the cheapest that fits the payment.
  Sources: the stack's `LDK_LSPS2_LSP` (comma-separated, all suggested; `.env.example`
  defaults to Megalith and Stable Channels on mainnet) and LSPs the owner adds (`pubkey@host:port`, optional token kept in `secrets/`).
  Stored as `lightning.lsps2` in `config`; Allod writes
  `{handoff}/lsps2.json`, ldk-server's entrypoint applies it (`ldk-lsps2.sh`), restarts on
  change (the page asks first) and reports what it runs with in `lsps2.active.json`
  (`{lsps, trust_0conf, started_at, request}`), which also drives the `jit_receive`
  capability. There is no JIT switch on Receive: every BOLT11 invoice with an amount
  (Receive, NWC `make_invoice`/`receive`, LNURL callbacks of own addresses) checks the
  usable channels' inbound (`Wallet::plan_receive`, `allod-core/src/wallet/jit.rs`) and,
  when it is short of the amount plus 1% (≥1,000 sats), goes through the cheapest LSP on
  its own, capped at the quoted fee. Allod asks each LSP's `lsps2.get_info` itself over its
  own BOLT 8 connection (`allod-core/src/lsps0.rs`; `GET /api/invoices/jit-quote`, and
  `GET /api/invoices/receive-plan` for what an invoice would do). The same page sets
  `auto` (default on) and the fee limit, `auto_max_fee_ppm` (5%, Allod's check only) and
  `auto_max_fee_msat` (10,000 sats), kept in `lightning.lsps2`. The cap in msat is also
  ldk-node's one global LSP fee limit (`max_fee_msat` in `lsps2.json` →
  `lsps2_max_total_lsp_fee_limit_msat`), so changing it restarts ldk-server; ldk-node
  takes no cap per invoice. A needed channel that cannot be had (below the minimum, no LSP
  offer, fee above the limit or the caller's `max_lsp_fee_msat`, checked against the
  quote) refuses the invoice (`INSUFFICIENT_INBOUND_LIQUIDITY`, NWC `OTHER`) rather than
  hand out one that fails at the payer. Callers pass `jit: false` to opt out, `true` to
  always ask for a channel. BOLT12 offers open a channel on their own (ldk-node decides,
  under the global cap); the LSP fee of such a payment comes as
  `counterparty_skimmed_fee_msat` and is booked like a BOLT11 JIT fee. A node without
  announced channels is reached only through the peer its offers name as introduction
  node (fixed when the offer is made): the wallet reconnects to the LSPs in use every 30 s
  (`Wallet::keep_lsps_connected`; ldk-node only reconnects to peers it has a channel
  with), domain sync retires a BIP-353 name's offer whose introduction nodes are neither
  LSPs in use nor channel peers (`retire_unreachable_offers`) so the name gets a new one,
  and `receive` hands out the invoice alone when no offer can be made. The reply to the
  payer goes straight to the payer's reply-path node, which ldk-node dials with its
  address from the graph. That needs ldk-node
  past lightningdevkit/ldk-node#999, which the ldk-server pin (upstream main) has. JIT
  payments need at least 5,000 sats: below that the LSP's reserve (≥1,000 sats), anchors
  and fees leave no room in a channel sized to the payment, and it never arrives.
  The page has two tabs (`?tab=liquidity&liquidity=buy|jit`; Settings → Lightning's tab is
  in the address too, so warnings link to `?tab=connectivity`): "Buy inbound" and
  "Just-in-time channels". Buy inbound buys inbound channels at Amboss Magma
  (`allod-core/src/domains/magma.rs`, mainnet only) through one dialog
  (`web/src/components/BuyLiquidity.tsx`: a slider of sizes, the cost in $ and sats,
  public only under Advanced), also offered on Node → Channels and on Receive when the
  node cannot receive the amount. A seller connects to the node, so the order carries its address from
  Connectivity (`connection_uri`): only Magma's GraphQL `account.liquidity.buy` takes one.
  Allod gets its own Amboss API key by signing Amboss's login challenge with the node key
  (`node_login`, then `api_keys.create`; kept in `secrets/amboss_api_key`, made again when
  refused or near expiry). Amboss refuses that login to a node without a public channel
  (every node buying its first), so Allod then makes an anonymous Amboss account
  (`session_login.create`; session key in `secrets/amboss_session`) and uses it for good:
  the order names the node by `connection_uri`, whatever the account; the owner accepts Amboss's terms once on the page. Main pays the
  hold invoice only after the owner confirms its amount (`liquidity_orders`, migration
  `0032`), or another wallet pays it from its QR code (the first channel: Main has none to
  pay through); Allod learns that payment from Magma's order state (`paid_from`
  `external`), never touching Main's ledger. The order is followed until Magma reports the
  channel open and linked to it.
  Sizes stop at 15M sats: LDK refuses inbound channels above 2^24 − 1 sats.
- **Accounts**: separate balances (Alby Hub style sub-wallets) on one double-entry ledger, each
  with its own statement, budget-free top-up/withdraw, NIP-05 names and Lightning addresses.
  A wallet (Main or an account) holds the balance; a connection is a key with permissions,
  budget, expiry and relays, and belongs to exactly one wallet (`apps.account_id`, `NULL` =
  Main, an account row's is its own id; migration `0035` replaced `apps.isolated`). Several
  connections can share an account: they see its whole history and each keeps its own budget;
  revoking one leaves the account alone, closing the account revokes them all. An account
  made on the Accounts page has its own key as its first connection (so do older ones); one
  made with a connection (New connection's Balance → New account…, NWC `create_connection`
  or an NWC-08 request with `isolated`) holds none (`wallet_pubkey IS NULL`). A connection
  inside an account can only make connections in that account or new accounts, never on
  Main, and never signs with the node key. The Accounts page groups accounts an app made
  under that app.
  An account's picture is, first found: its own `icon` (uploaded with
  `PUT /api/apps/{id}/avatar`, or an https link given to `PATCH /api/apps/{id}` that Allod
  fetches once; kept as `{data_dir}/avatars/<sha256>.<ext>` and served without a session
  at `/api/avatars/…`), the picture of the Nostr profile it is linked to, the Nostr profile
  picture of its NIP-05 name, a pattern from its key. Its own picture
  never changes that Nostr profile; removing it brings the profile picture back. An
  uploaded file goes when no connection or account shows it anymore.
  An account can be linked to the Nostr identity of the person it is for
  (`PUT /api/accounts/{id}/nostr`: an npub, nprofile, hex key or NIP-05 address on any
  domain, looked up from the node, own domains from their own names; migration `0036`,
  `apps.nostr_pubkey`). Owner only: apps never see it. The node fetches that profile's
  picture like an app icon and keeps it (`nostr_icon`, from `nostr_icon_from`), again
  once a day (`refresh_nostr_pictures`) so a new profile picture shows. The link also
  names the person in Activity (payments from or to that key), offers a free top-up of
  the account when Send pays them, and prefills the npub of a NIP-05 name made for the
  account (New account takes one too). The link dialog shows the NIP-05 name and Lightning
  address the profile states and offers the account's own from Allod instead (Allod cannot
  edit the profile: the person puts them in it). `GET /api/nostr/identity?q=` previews what
  an input names.
- **Public names**: NIP-05, Lightning addresses and BIP-353 names on domains the owner brings
  (with DNSSEC; DNS managed at deSEC or Njalla, domains bought through Njalla, a gateway
  rented at LNVPS or Sovereign Hybrid Compute when the node has no public address), and
  third-party names on twelve.cash, clank.money, ZEUS Pay and Alby.
  An own-domain address can pay into Main, an account, or another wallet: its "Pays into"
  takes a `nostr+walletconnect://` link (kept in `secrets/` as `ln_address_<id>_nwc`, migration
  `0031`), and the LNURL callback asks that wallet for the invoice (`make_invoice`, LUD-21
  through `lookup_invoice`; `allod-core/src/domains/external_nwc.rs`). Such an address is
  LNURL only: no BOLT12 offer or BIP-353 record, no prism. Zaps work: Allod keeps each
  invoice (`external_invoices`), learns a zap invoice is paid from the wallet's
  `payment_received` notifications when `get_info` lists them (one subscription per
  address; `lookup_invoice` every 5 minutes backs up a missed one), else by polling
  `lookup_invoice` until it expires, and signs the NIP-57 receipt with its zap key (sent
  through allod-nwc's public-only egress).
- **Rented gateways** (`allod-core/src/domains/rented.rs`): Allod buys, pays from Main, sets
  up over SSH and renews a gateway server, one step at a time kept in `gateways.provider_data`
  (`lnvps.rs`, `shc.rs` implement the `Rented` steps). LNVPS: NIP-98 with the gateway account
  key, BOLT11 per renewal. Sovereign Hybrid Compute (SHC, a Blesta customer API, prices in
  USD): Allod registers an account (`npub…@uid.ovh`, generated password, after the owner
  accepts SHC's terms) or uses the owner's (password or full-scope `shc_live_` key), kept in
  `secrets/shc_account`. It buys account credit (`POST /account/credit` returns a BOLT11),
  pays it within the cap, then settles the invoice from credit. SHC asks a confirmation for
  every spend; Allod answers it only inside the purchase and automatic renewal the owner
  approved, never above their cap. Terms: day, week, month or year; the owner can switch a
  running server's term from its next renewal, or now after SHC's preview of the cost
  (`/api/gateways/{id}/shc/term*`). A switch SHC refuses at renewal falls back to the
  current term, so the server still renews.
- **Access**: owners sign in with Nostr — NIP-07 browser extension or NIP-46 remote signer —
  and the API accepts NIP-98-authorized requests. Push notifications go to browsers/PWA.
  A paired NIP-46 signer stays paired in that browser (`allod.remotesigner` in localStorage:
  the browser's own client key, the signer and its relays) through sign-out and session
  expiry; the sign-in page then asks to confirm with it, and sends it nothing before that
  click. "Forget this signer" there deletes the pairing.
- **Deployment**: one Docker Compose bundle for VPS, wrapped as an umbrelOS app, a StartOS
  package, and a bootable ISO / Raspberry Pi image (proof of concept).

## Ground rules (highest priority)

- **Money**: never mark a payment settled or failed without the backend confirming it; validate
  balance and NWC budget under the ledger lock; every balance change is a balanced
  double-entry posting.
- **Access**: scope every API/NWC read and write by the owning connection or account; a
  connection never sees another app's payments.
- **Secrets**: recovery phrase, node keys and third-party tokens live as files in
  `{data_dir}/secrets/`, never in the database and never in logs.
- **No unlock step**: Allod trusts the machine it runs on — there is no password. Anything that
  weakens the host boundary must stay explicit (full-disk encryption is the owner's job).
- Public names must be re-checked against DNS before the UI calls them live; a purchase is
  never finished on the strength of a local guess.

## Layout

| Path | What |
|---|---|
| `crates/allod` | binary: `serve` daemon, CLI (`setup`, `setup-link`, `owner`, `healthcheck`), config loading |
| `crates/allod-api` | Axum HTTP API, auth (NIP-98), setup/claim routes, embedded web UI |
| `crates/allod-core` | business rules: setup, wallet + ledger, accounts, apps/NWC budgets, public names, domains, push |
| `crates/allod-db` | SQLite/PostgreSQL access; `migrations/{sqlite,postgres}` must stay in step |
| `crates/allod-ln` | `LightningBackend` trait, ldk-server client + event hub, mock backend for tests |
| `crates/allod-nwc` | relay subscriptions, request pipeline, NIP-47 handlers, contacts/zaps |
| `crates/allod-lnurl` | LNURL-pay client and LNURL server helpers |
| `crates/allod-keys` | BIP39 phrase, Nostr keys, file-backed secret store |
| `crates/allod-types` | shared enums and API types (network, chain mode, deployment info) |
| `crates/allod-gossip` | gossip sidecar (RGS snapshots verified against bitcoind's UTXO set) |
| `crates/allod-chain-proxy` | bitcoind RPC/REST proxy inside the ldk-server image: answers chain calls while bitcoind holds its chain lock |
| `crates/allod-e2e`, `allod-devtools` | e2e harness and developer CLI (`nwc-uri`, `nwc`, `check`) |
| `web/` | React 19 + Vite + Tailwind UI (embedded into the binary); Vitest + Playwright |
| `images/`, `deploy/` | Dockerfiles/entrypoints and the production Compose bundle + regtest overlay |
| `allod/`, `umbrel-app-store.yml`, `packaging/startos`, `iso/` | platform packages and appliance images |
| `android/` | NWC wallet app (`me.allod`), Kotlin Multiplatform + Compose: Android (published on Nostr, NIP-82/Zapstore, by `scripts/publish-app.sh` with the desktop packages) and Linux desktop (`just desktop-run`, `just desktop-package`); shared code in `app/src/jvmSharedMain` |

## First run and sign-in

- Interactive: `allod setup-link` prints a one-time browser link (`#setup=<token>`); the wizard
  connects a signer (becomes the owner), then creates or restores the recovery phrase and hands
  it to ldk-server. `--rotate` invalidates earlier links.
- Headless: `allod setup --owner <npub|hex> [--restore-file phrase.txt --birthday-height N]`;
  a new phrase can also take `--dice`, `--coins` (throws typed on stdin) or `--entropy-file`.
- A new phrase never comes from one random number generator alone:
  `BIP39(SHA-256("allod/seed/v1" ‖ 32 OS bytes ‖ client)[..16])`, where `client` (32 bytes,
  `client_entropy` in `POST /api/setup`) hashes the browser's own `getRandomValues`, its
  pointer/touch/key timings and optional dice or coin throws (`allod-keys/src/entropy.rs`,
  `web/src/lib/entropy.ts`, same test vectors). The response returns the sources
  (`seed_sources`) once, so the backup screen can check the phrase and print shell commands
  that recompute it offline.
- On Archipelago, setup can use the phrase Archipelago provides for Allod (normally derived from
  its own seed, `archipelago/allod/bip39/v1`; secret `ALLOD_ARCHIPELAGO_MNEMONIC` →
  `secrets/archipelago_mnemonic`, `POST /api/setup` mode `archipelago`): its randomness is
  Archipelago's, so nothing is mixed in. Allod says Archipelago's words restore the node only
  when `ALLOD_ARCHIPELAGO_MNEMONIC_SOURCE` is `node-seed`: Archipelago keeps a random phrase in
  the same file on a node without a saved seed. Otherwise the phrase is shown for backup like a
  new one. Never used to replace a phrase already set up; `GET /api/backup` reports
  `archipelago: covered|unconfirmed|separate`.
- Owner keys are managed on the host: `allod owner add|list|remove`. Removing the last owner is
  refused; this is also the recovery path when a key is lost.
- After sign-in the browser holds a session token; the web UI never sees the recovery phrase
  again except on the Backup screen.
- The setup wizard's and Backup screen's phrase step can also show the phrase as a SeedQR
  (Standard or Compact, plus a grid to copy by hand), behind its own button and hidden again
  when the page is hidden. It is drawn in the browser (`web/src/lib/seedqr.ts`) with plain
  square black modules: quirc, the decoder in Krux, Jade and Goldfish, misreads rounded
  finders and dot modules. Next to it: the master fingerprint and the on-chain wallet's
  BIP84 path (`m/84'/0'/0'`, `1'` off mainnet, no passphrase), which is how ldk-node derives
  its BDK wallet from the same phrase.

## Run it

### 1. Installer (VPS, Debian/Ubuntu)

```sh
curl -fsSL https://allod.me/install.sh | sh
```

The installer finds the release on Nostr (signed by the Allod release key) and downloads
it from Blossom with `allod release fetch` (`crates/allod-core/src/release.rs`), run from an
allod image that `scripts/render-bundle.sh` pins by digest in the released `install.sh`.

Installs to `/opt/allod` as root, or `~/allod` for a user with Docker access; installs Docker
only if missing. `--nightly` installs the nightly build (signet/testnet4 test only).
New installs run on mainnet unless `--network signet|testnet4` is given (not asked); no node
alias is set unless `ALLOD_ALIAS` is (public channels need one).
Without `--dir` it updates the stack of Compose project `allod` it finds (asking first).
`--name NAME` sets `COMPOSE_PROJECT_NAME` for a second stack on one host (own `--dir` and
ports too); a name already used by a stack in another directory is refused.

### 2. Docker Compose by hand

```sh
cd deploy
cp .env.example .env      # network, chain mode, passwords, COMPOSE_PROFILES
docker compose up -d
docker compose exec allod allod setup-link --base-url http://127.0.0.1:8029
```

The UI listens on `127.0.0.1:8029`. Reach it through an SSH tunnel, the `tor` profile, or the
`https` profile (Caddy + Let's Encrypt for `ALLOD_DOMAIN`).

### 3. umbrelOS

Add `https://github.com/frnandu/allod` as a community app store, then install Allod. The app
uses Umbrel's Bitcoin Node when installed (its own pruned node otherwise) and opens the wizard
through `app_proxy` with no setup link. See `docs/umbrel.md`.

### 4. StartOS

The package is its own repository, `github.com/frnandu/allod-startos`: a signed `.s9pk`
per architecture on its GitHub releases, sideloaded (allod.me's StartOS steps). Each server
release updates it (`docs/releasing.md`, step 4). `packaging/startos` here is an older copy.

### 5. Appliance ISO / Raspberry Pi (proof of concept)

`just iso`, `just iso-rpi`, `just iso-run` — see `iso/README.md`.

### 6. Regtest stack (development)

Requires `just`, Docker Compose v2, Rust 1.95, Node 22 with corepack.

```sh
just up                # build + start bitcoind, ldk-server (Alice), Bob/Carol, Electrs,
                       # relays, gossip sidecar, Allod; auto-setup and channel funding
just up-manual         # same, without auto-setup: run `just allod setup --owner npub1…`
just doctor            # verify every service and the channel ring
just bob bolt11-receive 10000sat
URI=$(just nwc-uri); just nwc "$URI" get_balance
just down              # stop, keep data        just reset   # stop + delete regtest data
```

The regtest stack uses image tag `:regtest` and its own ports/volumes, so it can run next to a
real deployment on one machine.

### 7. Split host development

```sh
just run               # Allod on the host against the regtest stack (UI 127.0.0.1:18029)
just infra             # only the Docker side, if Allod already runs elsewhere
just web-dev           # Vite with hot reload, proxying to ALLOD_API_URL
just host-dev          # host Allod + Vite against the production stack in deploy/compose.yaml
```

`just ship <ssh-target> [services] [dir]` (`scripts/ship.sh`) builds stack images here and
swaps them into a running stack elsewhere over SSH, for tests without a release. It writes
nothing on that host besides the images: its next `docker compose up -d` or update restores
the stack's own images. `ALLOD_SHIP_CHECK=1` only checks the remote stack.

`just run` starts `just infra-fast` when needed and finishes bootstrap (Alice's phrase comes
from the host process, her TLS cert and macaroon come back through `deploy/.dev`).

> **host-dev caveat**: `scripts/host-dev.sh` runs a cleanup trap on exit that stops the host
> processes, restores the Allod container and chowns the named volumes back to the container
> uid. Killing one of its children (the Allod process, Vite) runs that cleanup: the host
> backend then loses write access to its SQLite file (`attempt to write a readonly database`)
> and Vite/proxy disappear. Stop the script itself, or restore ownership with its own
> `chown -R 0:1000` volume command before restarting pieces by hand.

### 8. Tests

```sh
just check             # fmt-check, clippy, Rust + web unit tests, web lint, image tests, trim
cargo test --workspace # Rust only
(cd web && corepack pnpm test)
just e2e               # doctor + API/NWC scenarios against a running regtest stack
just e2e-ui            # fresh stack; Playwright drives the setup wizard and sign-in
just e2e-matrix        # the stack against every chain mode
```

## Configure

Precedence: **CLI flags > environment > TOML file (`ALLOD_CONFIG`) > defaults**. `allod serve`
takes every setting as a flag and env var; `deploy/.env.example` documents the stack-level
ones. Defaults: data dir `~/.allod`, database `sqlite://~/.allod/allod.db`, listen
`127.0.0.1:8029`, secrets in `~/.allod/secrets`.

Settings that matter most in a deployment:

| Setting | Meaning |
|---|---|
| `ALLOD_NETWORK` | `bitcoin` (default), `signet`, `testnet4`, `regtest`; startup fails if ldk-server disagrees |
| `ALLOD_CHAIN` | how the stack reaches the chain: `bundled`, `bundled-rest`, `external-bitcoind`, `esplora` (`electrum` moves to Esplora: the provider's server, else `LDK_ESPLORA_URL`; `ldk-electrum.sh`); switchable at runtime in Settings → Bitcoin |
| `COMPOSE_PROFILES` | `bundled` (bitcoind in the stack) plus optional `https`, `tor`, `backup`, `postgres`, `updates` (update button in the web UI; its service can use Docker) |
| `ALLOD_DOCKER_SOCK` | Docker's socket for the `updates` profile (rootless Docker; the installer sets it) |
| `ALLOD_HTTP_BIND` | UI bind address (`127.0.0.1:8029`); keep loopback and front it with HTTPS/Tor |
| `ALLOD_PUBLIC_URL`, `ALLOD_DOMAIN`, `ACME_EMAIL` | public HTTPS URL used in links and the `https` profile's certificate |
| `ALLOD_RELAYS`, `ALLOD_CLIENT_RELAYS`, `ALLOD_PROFILE_RELAYS` | NWC relays, relays written into NWC links, relays for contacts/profiles |
| `ALLOD_NODE_EXPLORER_URL` | explorer link template (`{pubkey}`); empty disables links |
| `ALLOD_DNS_RESOLVER` | DNS server (`ip:port`) for the DNSSEC proofs used with BIP-353 names |
| `ALLOD_DATABASE_URL` | `sqlite://…` (default) or `postgres://…` (with the `postgres` profile) |
| `ALLOD_LOG`, `ALLOD_LOG_FORMAT` | tracing filter (default `info`) and `text`/`json` |
| `BITCOIN_PRUNE`, `BITCOIN_DBCACHE`, `BITCOIN_MEMORY_LIMIT`, `BITCOIN_SYNC_TUNING` | bundled bitcoind sizing (`BITCOIN_PRUNE=auto` sizes to the disk) |
| `LDK_LSPS2_LSP`, `LDK_LSPS2_LSP_TOKEN` | LSPs for just-in-time receive channels (comma-separated, tokens in the same order); empty disables |
| `LDK_PAYMENT_RETRY_TIMEOUT_SECS`, `LDK_PAYMENT_RETRY_ATTEMPTS` | Bundled ldk-server retries outbound payments over other routes for 45 seconds by default. Set only one option. Zero attempts disables retries. |
| `LITESTREAM_*` | `backup` profile replication of the SQLite databases |

- `ALLOD_MODE=managed` (bundle with ldk-server) or `standalone` (an ldk-server you run
  yourself, with `ALLOD_LDK_SERVER_ADDRESS`/`CERT_FILE`/`MACAROON_FILE`).
- `ALLOD_ARCHIPELAGO_SETUP_PUBKEYS` lets Archipelago signer identities claim
  first-run setup with NIP-98 instead of a host link; requires
  `ALLOD_PLATFORM=archipelago`. The Archipelago image and manifest set both
  (`packaging/archipelago`); CI publishes the image as `allodme/allod-archipelago`.
- Secrets never enter the database: third-party tokens, the recovery phrase and the node
  credentials are files under `{data_dir}/secrets/`.
- `ALLOD_SKIP_BACKUP_CHECK` and the hidden `ALLOD_*_URL` and `ALLOD_RELEASE_*` stand-ins are testing-only.

## Working in the code

- Keep HTTP errors in the `{"error": {"code", "message"}}` shape; use the `ApiError` helpers.
  Extra machine-readable fields (e.g. `invoice`) go next to `message`.
- Migrations: add one to `crates/allod-db/migrations/sqlite` **and** `.../postgres`, same
  version number, and keep both dialects working (CI runs SQLite; PostgreSQL is supported).
- Money paths belong in `allod-core` (`wallet`, `apps`, `accounts`), tested under
  `#[cfg(test)] mod tests` next to the code; handlers stay thin.
- New config is a field on `ConfigArgs` with an env var, plus `.env.example` and README/AGENTS
  updates when it affects a deployment.
- Web: SWR for server state, Tailwind tokens (`bg-surface`, `text-muted`, `border-line`…), UI
  primitives from `components/ui`, one screen per route; add a Vitest case in
  `web/src/App.test.tsx` for user-visible flows.
- Tests run without Docker (`cargo test --workspace` skips `#[ignore]`d e2e); anything that
  needs the stack belongs in `allod-e2e` or Playwright.
- CI runs the Rust tests with `cargo nextest run --profile ci` (`.config/nextest.toml`),
  each test in its own process and many at once: a test may not rely on another one in
  the same binary. The integration tests of `allod-api` and `allod-nwc` are modules of one
  binary per crate (`tests/it/main.rs`, shared harness in `tests/it/common`): add a file
  there and a `mod` line, not a new file under `tests/`, which would link a binary of its own.
  The NWC harness serves its relay with `TCP_NODELAY`; keep waits in tests on polling, not
  on fixed sleeps.

## Checks before you push

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd web && corepack pnpm lint test build   # pnpm from web/: corepack needs web/package.json's pin
just compose-check               # when touching deploy/compose.yaml or .env.example
```

## Releasing

A server release (`vX.Y.Z`) follows `docs/releasing.md` step by step: CHANGELOG section,
CI on the exact commit, tag to GitHub, `publish-nostr.sh` (server only), the umbrelOS
bump, the served installer. It lists the traps met before (cancelled vs failed CI runs,
yanked crates, tags that differ on Nostr, editing a script while it runs). The Android
app has its own versions, tags (`android-vX.Y.Z`) and script (`publish-app.sh`, Android and
Linux desktop), and is released only when asked.

This repository's forge is Grasp (git over Nostr; ngit, gitworkshop.dev),
not GitHub or GitLab. Use ngit for issues, pull requests, reviews, CI and
releases. Before any of those tasks, including pushing a pull request
branch, run `ngit --help` and follow its workflow map. If ngit is
missing, install it from https://ngit.dev/install.
