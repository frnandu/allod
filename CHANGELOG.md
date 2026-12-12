# Allod: changes

Each server release has a `## <version>` section (e.g. `## 0.5.3`), newest first: short
bullets for the people running Allod. `scripts/release-notes.sh` reads it for the Nostr
release (`scripts/publish-nostr.sh`), the GitHub release and umbrelOS: `releaseNotes` in
`allod/umbrel-app.yml` must hold the same bullets (CI checks it). Start a section with
`just release-notes <version>`, which lists the commits since the last release to edit.
The Android app has its own versions and changes: `android/CHANGELOG.md`.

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
