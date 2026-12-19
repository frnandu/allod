# Allod for Android

A Nostr Wallet Connect wallet for Android (package `me.allod`), made for Allod and usable
with any NWC wallet service. It gets push notifications through Allod's NWC extension
`register_push` and UnifiedPush, and updates itself from Allod's NIP-82 releases on Nostr
(also listed on Zapstore). Its version follows the Allod release it ships with.

It can:

- hold several wallets (`nostr+walletconnect://` links: paste, scan, or open the link) and
  switch between them from Home;
- show the balance in sats or ₿ and, optionally, a fiat currency (the average of CoinGecko,
  Yadio and Blockchain.info, as in BitBlik; Settings → Display, each source's rate under
  Exchange rate). With fiat off no exchange rate is fetched;
- send to BOLT11 invoices, BOLT12 offers (`lno1…`, paid with NIP-47 `pay`, or `pay_offer`),
  BIP-321 `bitcoin:` URIs with `lightning=`/`lno=`, Lightning addresses and LNURL-pay, and
  BIP-353 names (`₿user@domain`). A BIP-353 record is only used when its DNSSEC signatures
  check out on the phone from the root keys (dnsjava's validating resolver), so the DNS
  server need not be trusted. A bare `user@domain` is tried as BIP-353 first, then as a
  Lightning address;
- receive with a reusable BOLT12 offer, a BOLT11 invoice or the connection's Lightning
  address (`lud16` in the link), and see the payment arrive;
- list transactions (top bar), with details per payment;
- turn on push notifications through a UnifiedPush distributor such as ntfy; each wallet
  registers its own UnifiedPush instance and endpoint;
- open `lightning:`, `bitcoin:` and `lnurlp:` links;
- pay and be paid by holding two phones together (NFC, Android; see below);
- connect other apps to a wallet in one tap (NWC-08, Nostr flow): an app's
  `nostr+walletauth://` (or `nostr+walletauth+allod://`) link or QR code opens a confirmation
  screen; on approval the app calls `create_connection` on a wallet whose connection may
  create connections (Allod: the superuser permission), passing the app's `state` and relays
  on, then opens the app's `return_to` link with `relay_url`, `wallet_pubkey` and `state`.
  NWC-07 deep links (`nostrnwc://connect`, `nostrnwc+allod://connect`; any host, as Yana sends
  `nostrnwc://bla`) use the same screen:
  the phone makes the connection's key and opens the app's `callback` with the whole
  `nostr+walletconnect://` link in `value`. The user picks the budget (an app's own
  `max_amount` can only be lowered) and the expiry, and sees where Allod returns;
- ask for the fingerprint or screen lock (Settings → Security), export a wallet's
  connection link, switch between light and dark (or follow Android), and hide the balance;
- find, download and install its own updates, and show what's new after an update.

## Build

Needs JDK 17 and the Android SDK (`ANDROID_HOME`, or `sdk.dir` in `local.properties`).

```sh
cd android
./gradlew assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

A debug build is the package `me.allod.debug`, labelled "allod debug", so it installs next to a
release build. Each has its own wallets and settings.

## Desktop (Linux)

The app is Kotlin Multiplatform with Compose Multiplatform: the same code runs as a desktop
app (JVM; Linux packages for now, macOS and Windows need only their packaging).

```sh
cd android
./gradlew :app:run                       # run it (just desktop-run)
./gradlew :app:run --args='nostr+walletconnect://…'   # open a link, as Android would
just desktop-package                     # .deb and AppImage in app/build/dist
```

`just desktop-package` (`scripts/desktop-package.sh`) builds both Linux packages for this
computer's CPU: Gradle's `packageDeb`, and `packageAppImage` wrapped into an AppImage with
`appimagetool` and the static type 2 runtime (no libfuse2 needed), both downloaded once and
pinned by SHA-256. Packages are built on the OS and CPU they are for (jpackage), and carry only
that platform's rust-nostr native library. jpackage also takes the .deb's dependencies from
the build machine, so a .deb built on Ubuntu 24.04 needs Ubuntu 24.04 / Debian 13 or newer;
the AppImage runs on older systems too.

Releases: `scripts/publish-app.sh` builds both from the release tag and publishes them in the
app's NIP-82 release (`me.allod@<version>`, platform `linux-x86_64`, or `linux-aarch64` when run
on an arm64 machine) next to the APK, with MIME types `application/vnd.debian.binary-package`
and `application/vnd.appimage`.

Updates: a copy started from an AppImage or installed from the .deb updates itself from those
releases, like the Android app (same release key, the download must match the signed hash).
The AppImage downloads the new one and swaps its own file (the folder must be writable); the
.deb is installed with `pkexec dpkg -i`, which asks for the password. Allod then restarts.
A copy run from Gradle or installed any other way offers no updates. Settings and the encrypted wallet list live in
`~/.config/allod` (`$XDG_CONFIG_HOME/allod`, or `ALLOD_DESKTOP_DIR`); `ALLOD_DEBUG=1` prints
the activity log to stderr.

What differs from Android:

- Secrets are encrypted with AES-256-GCM under a random key in `secret.key` next to them,
  readable only by the user: it guards against other accounts and stray copies of the
  settings, not against software running as the user. There is no hardware keystore.
- No unlock before paying (no system prompt to ask), no push notifications (no UnifiedPush
  distributor: balances refresh while the app is open), no camera (paste, type, or import a
  picture of a QR code), no NFC.
- Escape goes back. Share copies to the clipboard.

## Tap to pay (NFC)

NFC carries only what is to be paid; the payment itself goes over Lightning, after the payer
confirmed it.

- **Receive**: while a code is on screen (and the app is unlocked), the phone acts as an NFC
  Forum Type 4 tag (host card emulation, `TapService`) holding that code as a link:
  `lightning:<invoice or address>` or `bitcoin:?lno=<offer>`. Any wallet that opens such links
  from NFC tags can pay it. At any other time the phone answers that there is no tag.
- **Pay**: with the phone unlocked, such a link opens the confirm screen, with the app closed
  too (Android asks which app when several wallets open it). On Send, which says whether NFC is
  on, the app reads tags itself (reader mode), including text records, smart posters and web
  links with a `lightning=` LNURL. From then until the payment is done further reads are
  ignored, since the phones often still touch.

On contact both phones light up at the top edge. Then they show the money going over
(`ui/TravelingAmount.kt`): while the payer's wallet pays, grains rise from the amount and
slowly begin to empty it from the top (never half of it); once paid, the rest streams over the
screen's top edge, and on the payee's phone the stream comes in over the top edge and builds
the amount up. Until then the payee sees the amount unfilled, with a few grains that slowly
begin to fill it (never half of it), or a bolt when the code has no amount. Back shows the code
again, and a later payment still arrives the same way.

When it comes to nothing, no new grains follow; once the last ones have arrived, what is left
in the digits melts into a puddle, and the phone says why: the payer's in plain words and the
wallet's own (`paymentFailure` in `Payer.kt`), the payee's after 90 seconds only that nothing
arrived, since no one tells it more. A payment the wallet is still working on has not failed:
it is looked up until its outcome is known.

The amount leaves, and arrives, only once that phone's own wallet confirmed the payment, so
neither shows money that did not move; the payee's wallet tells its phone with a NWC
notification (see below). Nothing is exchanged between the phones for it, so it also plays with
another wallet on the other side. Each phone writes the amount once: as it was entered or
priced there, else in the unit Home shows the balance in. With the system's animations off, the
result shows at once.

When both phones have Receive open, neither becomes the payer. From Android 15 a phone on
Receive does not look for tags at all; before, the two phones take turns and may need a second
try. Cards that pay (`lnurlw`, such as Bolt Cards) are not supported.

Trying it takes two phones with NFC, the payee's with host card emulation (`adb shell pm list
features | grep nfc` shows `android.hardware.nfc.hce`); the emulator has no NFC.

With one phone and a debug build, adb can stand in for the other one (all but the radio):

```sh
# The phone pays: as if it had read this link from a tag.
adb shell am start -n me.allod.debug/net.allod.wallet.MainActivity \
  -a android.nfc.action.NDEF_DISCOVERED -d 'lightning:name@example.com'
# The phone is paid: with Receive open, as if a payer's phone had read it. Prints the link;
# then pay it from another wallet: the amount arrives once that payment does.
adb shell am broadcast -n me.allod.debug/net.allod.wallet.FakeTapReceiver
```

## Try push notifications

1. Run an Allod build that has `register_push` (Settings → Notifications lists devices
   "Via connection").
2. In Allod, create a connection with the **notifications** permission, plus receive and
   send for the wallet screens. Open its link on the phone, or scan its QR code in the app.
3. On the phone, install a UnifiedPush distributor: **ntfy** (Play Store or F-Droid),
   **Sunup** (Mozilla's push servers) or **gCompat-UP** (Google's, needs Play Services or
   microG). Without one, the app offers "Install ntfy" and the UnifiedPush list of
   distributors. Allod only accepts public `https` push endpoints, so a self-hosted ntfy
   needs a public https address.
4. Connect. When the wallet offers `register_push`, push turns on by itself with the
   default distributor (the one chosen before, else the first installed). The
   **Push distributor** dropdown switches to another one or turns push off.
   The **Activity log** shows each step; `register_push accepted: …` means push is on.
5. Pay an invoice from the app's Receive card, or any payment into this connection's
   account. The phone shows "Received … sats", even with the app closed.

Allod encrypts every push to the keys the app registered (RFC 8291); ntfy only relays
ciphertext. No Allod or app developer server is involved.

## How it works

Source sets (`app/src`): `jvmSharedMain` holds nearly everything and is shared by Android and
desktop (both JVMs, so it may use JDK APIs); `androidMain` and `desktopMain` hold the platform
edges behind the `expect` declarations in `Platform.kt`, `ui/PlatformUi.kt`, `ui/Scanner.kt`,
`ui/Tap.kt` and `update/Updater.kt` (`AppPackage`); `commonMain/composeResources` holds the fonts and icons.

- `Nwc.kt`: NIP-47 requests (kind 23194) and responses (kind 23195), NIP-44 encrypted,
  using the rust-nostr bindings for keys, encryption and relays; notifications (kind 23197)
  while the app runs.
- `Notices.kt`: how the app learns of payments. `payment_received` refreshes the open screen and
  completes Receive. Only while none can come (the connection has no notifications permission,
  or its relays are away, and once after such a gap) Receive asks for the codes it made with
  `lookup_payment` (`lookup_invoice` where a wallet has only that), every 4 s, every second
  after a tap. A Lightning address or BIP-353 name has nothing to look up: without notifications
  its payments show on Home only. Send, when a payment got no answer, waits for `payment_sent`
  and looks it up for failures (by hash; a paid offer among the latest transactions).
- `Wallets.kt`: the wallet list (`Wallets`) and push (`Push`); `AndroidPlatform.kt` has the
  UnifiedPush `PushReceiverService`, the notification channel, Keystore and unlock prompt.
- `pay/`: decoders for BOLT11, BOLT12 offers, BIP-321 and LNURL (`Codec.kt`), BIP-353 with
  DNSSEC (`Bip353.kt`), LNURL-pay (`Lnurl.kt`), and `Resolve.kt`, which turns any pasted or
  scanned string into something to pay. `Payer.kt` pays it with the right NWC method.
- `pay/Tap.kt`: NFC's data formats (NDEF, the Type 4 tag's commands); `ui/Tap.kt` has the
  platform's part.
- `Fiat.kt`: exchange rates (averaged over three sources), the chosen currency and the unit.
- `ui/`: Compose screens (Home, Send, Receive, Transactions, Settings) and a small back stack.

Unit tests: `./gradlew testDebugUnitTest desktopTest` (the shared tests run on both; BOLT 11/12 test vectors, BIP-321, names, LNURL).
`ALLOD_BIP353_LIVE=1` also resolves a real BIP-353 name over the internet.

## Safety checks

- Every NWC request carries a NIP-40 expiration a little after the app stops waiting, so a
  request a relay delivers late is dropped by the wallet. When the wallet does not answer in
  time the app does not offer Pay again: it shows "Result unknown" and looks the payment up
  in `list_transactions`.
- An LNURL server's own claim to be `name@domain` is shown only for its own domain.
- Offers priced in a currency show an estimate in sats; without a rate, paying needs an
  explicit confirmation.
- Text from wallets, invoices, offers and LNURL servers is cleaned of bidi and control
  characters before it is shown. A new wallet is named after its Lightning address or node
  alias before the name its link gives itself.
- Invoices and offers the wallet makes for Receive are checked (amount, network, description,
  expiry) before they are shown.

## Updates

The app checks for new versions on Nostr (NIP-82, the events Zapstore uses): kind 30063
releases of `me.allod` (the package name) on channel `main`, signed by the Allod release key, pointing at
kind 3063 APK assets. Settings → About → App updates shows the state and the release notes;
Home shows a band when an update is waiting. An update is offered only when the asset's
`version_code` is above the installed one, it lists this phone's ABI and API level, and its
`apk_certificate_hash` is the installed app's certificate. The APK must hash to the signed
`x`, be this package with that version code, and is installed with Android's
PackageInstaller (the user allows "install unknown apps" once and confirms). Automatic checks
run at most every 12 hours when the app opens and can be turned off.

A debug build has its own package and the debug key, so it never takes a release APK: install a
release build to get updates.

## Publishing

The app is its own NIP-82 application, `me.allod` (the package name), next to the server's
`allod`, both signed by the Allod release key, each with its own script:

| Command | Publishes |
|---|---|
| `scripts/publish-nostr.sh 0.5.4` | server only (tag `v0.5.4`) |
| `scripts/publish-app.sh 0.4.7` | app: Android and Linux desktop, from tag `android-v0.4.7` (or `--ref <tag>`) |

Versions need not move together: an app-only fix takes the next free version and its own
`android-v<version>` tag. The app is built from the tag with `-Pallod.version=<version>`
(versionName = version, versionCode derived from it: see `app/build.gradle.kts`), checked
with `scripts/android-release-check.sh apk` (package, version, version code, not debuggable,
signed by the pinned key, ABIs), and published with its `## <version>` section of
`CHANGELOG.md` as release notes, also on the Zapstore relay. Nightlies have no Android build.

Once, before the first release:

1. `scripts/android-release-key.sh` creates the release key (default
   `~/.config/allod/android-release.jks`) and writes its certificate's SHA-256 to
   `android/release-cert.sha256`. Commit that file. Back up the keystore and its password:
   every future version must be signed with it, or installed apps refuse the update.
2. The first publication also creates the NIP-82 app (name, icon from allod.me,
   `app-description.md`, platforms); the script lists it before asking to publish.

The app's version is `version.properties` (`version=X.Y.Z`), and nowhere else; the package
name `me.allod` is both `applicationId` and `namespace` in `app/build.gradle.kts`, and
`just android-check` refuses any other id in the build files. Zapstore reads the source at
the release's tag and flags an APK whose package or version the source does not declare
("Differs from source"), so the tag must point at a commit with that version.

Each release:

```sh
just android-version 0.4.3        # version.properties + a "## 0.4.3" section in CHANGELOG.md
$EDITOR android/CHANGELOG.md      # the release notes
just android-check
git commit -am "Android 0.4.3" && git push && just sync-master
git tag android-v0.4.3 && git push github android-v0.4.3
export ALLOD_ANDROID_KEYSTORE=~/.config/allod/android-release.jks ALLOD_ANDROID_KEYSTORE_PASSWORD=...
scripts/publish-app.sh 0.4.3
```

An app version may share its number with a server release (app 0.5.0 next to server
`v0.5.0`): the release event names the commit of `android-v<version>`. `--skip-desktop` leaves out
the Linux packages. Publish only with the script, never `zsp publish`.
It needs JDK 17, the Android SDK and `ngit` logged in to the Allod account.

### First release (0.4.1)

The server's 0.4.1 is already on Nostr, so the app goes out alone:

```sh
scripts/android-release-key.sh                     # once; commit android/release-cert.sha256
git tag android-v0.4.1 <merged commit> && git push github android-v0.4.1
export ALLOD_ANDROID_KEYSTORE=~/.config/allod/android-release.jks ALLOD_ANDROID_KEYSTORE_PASSWORD=...
just android-check
scripts/publish-app.sh 0.4.1
```

## Security notes and limits

- Connection secrets are encrypted with an Android Keystore key, in StrongBox where the
  phone has it (`SecureStore.kt`). The key is not bound to the screen lock (background
  requests need it, and Android deletes such keys when the lock is removed), so a rooted or
  compromised phone can still use the secrets. Give the phone's connection a budget.
- Settings → Security can ask for the fingerprint or screen lock before opening the app
  and/or before payments (optionally only above an amount); changing it needs an unlock.
  A pasted connection link is cleared from the clipboard once the wallet is connected.
- No on-chain sends (NWC has no method for them).
