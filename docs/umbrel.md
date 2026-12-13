# Allod on umbrelOS

This repo is also an umbrelOS community app store (SPEC §2.3.6): `umbrel-app-store.yml`
(store id `allod`) and the app package `allod/` sit at the repo root, because umbrelOS
only looks for `<app-id>/umbrel-app.yml` one level below the root.

## Install

1. In umbrelOS, open App Store, then the `...` menu, then Community App Stores.
2. Add `https://github.com/frnandu/allod` and open the "Allod" store.
3. Install Allod.

Open Allod from its umbrelOS tile. umbrelOS signs the user in before forwarding the
launch: on umbrelOS 1.x through the app's `app_proxy` container, on 2.x from umbreld on
the host (there is no `app_proxy` container), which reaches Allod from the host's side of
`umbrel_main_network`. Allod trusts exactly those two sources
(`ALLOD_TRUSTED_SETUP_PROXY=allod_app_proxy_1,gateway`, `gateway` being its own default
gateway) and grants the browser a short-lived setup claim, so the setup wizard opens
directly—no command, token, or secret file. Allod's port is never published on Umbrel, so
nothing else can send from the gateway address. Requests from anywhere else still
require `allod setup-link`.

umbrelOS pulls the default branch (`master`) every 5 minutes, but only offers an update
when `version` in `allod/umbrel-app.yml` changes, so bump it with every package change.
Edits on `master` reach new installs right away.

## Chain source

The package declares no app dependency. On the first start, `exports.sh` checks for
Umbrel's Bitcoin Node app (`bitcoin`):

| Bitcoin Node app | Allod uses | Containers |
|---|---|---|
| installed | that node over RPC (`10.21.21.8:8332`, its credentials and network) | `allod`, `ldk-server`, `gossip`; `bitcoind` idles as a standby |
| not installed | its own pruned Bitcoin Core (sized to the disk, at most 50 GB), mainnet | the same four, `bitcoind` running |

`hooks/pre-start` saves the choice to `data/umbrel-chain.env`. Later starts keep it, so
installing or removing the Bitcoin Node app afterwards does not move the node. To change
the source, use Allod's Settings > Bitcoin > Chain source.

Bitcoin Knots (`bitcoin-knots`, `10.21.21.7:9332`) counts like the Bitcoin Node app. If
the owner replaces one with the other (uninstalls Knots, installs Bitcoin Node, or the
reverse), the next start of Allod follows the app now installed, provided it runs on the
saved network. The saved choice is kept, so Allod goes back if the first app returns.

If the Bitcoin Node app stops answering for 3 minutes (for example you uninstalled it),
Allod shows a banner offering to start the standby node, which then syncs (hours to days)
before the Lightning node starts again. A public server in Settings is the faster
stopgap. To test it: install the Bitcoin Node app, install Allod, uninstall the Bitcoin
Node app, wait for the banner, click "Start built-in node", then check
`sudo docker logs allod_bitcoind_1` for `[standby] started by Allod`.

The Bitcoin Node app can itself be pruned: its Settings > Optimization > Prune Old
Blocks. Allod works with a pruned node.

## Lightning connectivity

Settings > Lightning > Connectivity offers the same options as the Compose bundle:

| Option | How it works on Umbrel |
|---|---|
| Tor | `tor-proxy` publishes the node's onion service while Allod keeps `data/tor-control/lightning`, and writes the address back to `data/tor-control/lightning.onion`. Umbrel's own Tor cannot add a hidden service at runtime, so the app runs its own. Allod checks the onion through Umbrel's Tor proxy, and ldk-server's outbound Tor connections use it too. |
| Gateway | `tunnel` connects out to the gateway over WireGuard and passes Lightning connections on to ldk-server; no port forward. It needs `NET_ADMIN` for `wg0` in its own network namespace, and WireGuard in the host kernel. |
| Home IP | ldk-server's host port 9736 (router forward to it). |

ldk-server has two listeners: 9735 inside the app (onion service and tunnel) and 9734
behind host port 9736, which stays closed unless the home IP option is on. With Tor or a
gateway alone, the node is not reachable at the home IP.

## Own domains over HTTPS

A gateway also carries HTTPS for the owner's domains (LNURL, Lightning addresses,
NIP-05): it passes port 443 through the tunnel to the app's `caddy`, which gets
certificates on demand for the domains Allod serves (`/api/internal/tls-ask`) and passes
only those paths on to Allod. Caddy publishes no host port, so umbrelOS and other apps
keep 80 and 443, and the web UI stays behind Umbrel's login. Let's Encrypt validates over
TLS-ALPN on 443 (the HTTP challenge is off: the gateway does not pass port 80). Allod
checks each domain's HTTPS at `allod_caddy_1:443` (`ALLOD_TLS_CHECK_ADDR`).

Without a gateway, a domain answers BIP-353 wallets only: the "this machine's public IP"
path would need a router forward to a host port 443, which the package does not publish.

`hooks/pre-start` creates `data/tor`, `data/tor-control`, `data/tunnel`, `data/caddy` and
`data/caddy-config` owned by uid 1000 on installs that predate them. `tor-proxy` and
`caddy` run as 1000 for the same reason.

## Test on a umbrelOS VM

1. Add `https://github.com/frnandu/allod` as a community app store (see Install). The
   store follows `master`, so push package changes before testing them.

2. Iterate. Bump `version`, push, then refresh the store (or wait up to 5 minutes for
   umbrelOS's periodic pull). You can also uninstall and install again.

   To test the other chain mode, uninstall Allod, install or remove the Bitcoin Node
   app, and install Allod again. Uninstalling deletes the saved choice along with the
   app data.

3. Debug over SSH (`ssh umbrel@<vm-ip>`, password = your umbrelOS password):

   ```sh
   sudo cat /home/umbrel/umbrel/app-data/allod/data/umbrel-chain.env
   sudo docker ps --filter name=allod_
   sudo docker logs -f allod_ldk-server_1
   sudo docker logs -f allod_tor-proxy_1     # "Lightning node onion: ..."
   sudo docker logs -f allod_tunnel_1        # "configuration applied", Lightning forwarding
   sudo docker logs -f allod_caddy_1         # certificates for your domains
   ```

If image pulls hang with "TLS handshake timeout" while the host pulls fine, the host
probably routes VM traffic through a VPN with a small MTU. Clamp TCP MSS on the host:
`sudo iptables -t mangle -A FORWARD -p tcp --tcp-flags SYN,RST SYN -j TCPMSS --clamp-mss-to-pmtu`.

## Before submitting upstream

- Images must be multi-arch (amd64 and arm64, for Raspberry Pi).
- Pin images from a release tag instead of a nightly.
- Drop `icon` (the Umbrel team hosts official icons) and add the gallery/PR fields.
- Run `npm run lint:apps -- allod --check-images` in a `getumbrel/umbrel-apps` checkout.
