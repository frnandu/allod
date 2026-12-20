# Allod app (Android and Linux desktop): changes

Each release has a `## <version>` section (the app version, `android/version.properties`).
`scripts/publish-app.sh` publishes that section as the NIP-82 release notes: Zapstore shows
them, and the app shows them in "What's new" after updating. Write for users, newest first.
The app shows the notes as plain text: short one-line bullets, no headings.

## 0.7.0

- New: NFC tap to pay: hold two phones together to pay or get paid, no scanning
- The amount flies from one phone to the other as it moves
- Failed tap payments say why, and never double-pay
- Prices show the usual currency symbol on its usual side, or the code if you prefer
- Fix: "Download and install" reacts at once and only once
- Fix: a long balance no longer gets cut off, also with large text on a small phone
- Fix: turning the phone no longer sends you back to Home, and a payment cannot be left halfway with Back
- Fix: Transactions no longer stops with an error on a repeated entry, and keeps your place after opening one
- Fix: sheets and dialogs are hidden while the app is locked
- Pay stays at the bottom of the screen, a failed tap payment says why at once, and a typed address is kept after an error
- "Copied" shows when you copy, the screen stays on while Receive waits, errors read well in dark mode, buttons have more contrast
- Quicker screen changes, and a check mark that pops with a tap when paid

## 0.6.0

- Amounts: large centered digits like the balance, with the other unit (sats or fiat) underneath, tap to switch
- Amounts start in fiat when Home shows your balance in fiat; "." and "," both type the decimal mark and pasted amounts keep their value
- Receive is one screen: "Reusable" (your addresses and BOLT12 offer) or "Single use" (an invoice), with the QR code fitting small screens
- An invoice shows how long it can still be paid; once expired, one tap makes a new one
- Paying a Lightning address that has a BIP-353 record and also answers LNURL lets you choose which to use
- Payments received from a prism split now show their note in the list and details
- The Android camera reads QR codes in motion faster, including dense ones

## 0.5.2

- Android: the camera now reads dense QR codes, such as a wallet connection link
- Apps you connect through Allod now show their own icon in your node's connection list

## 0.5.1

- New: Allod for Linux desktop, as a .deb or an AppImage, from the same release
- Android and desktop now share one codebase (Kotlin Multiplatform)
- The desktop app updates itself from signed releases, like the Android app
- One unreachable relay no longer slows down every payment and refresh
- Connect links from apps that send other nostrnwc:// forms (such as Yana) now work

## 0.4.6

- NWC-08 1-click flow

## 0.4.5

- fixing zapstore issue

## 0.4.4

- Zapstore now links the listing to the app's source code

## 0.4.3

- Connecting a wallet now scans with the same camera screen as Send, with torch, picture import and paste
- The logo's typeface on the welcome screen

## 0.4.2

- testing zapstore updates from in the app

## 0.4.1

First release: a Lightning wallet for your Allod node, or any Nostr Wallet Connect wallet.

- Several wallets, switched from the home screen
- Pay invoices, BOLT12 offers, Lightning addresses, LNURL, bitcoin: links and ₿names (DNSSEC-checked)
- Scan, import from a picture, type or paste what to pay
- Receive with a reusable offer, an invoice or your Lightning address
- Transaction history, budget card, tap the balance to hide it
- Sats or ₿, optional fiat in 47 currencies
- Push notifications via UnifiedPush, no Google needed
- Fingerprint or screen lock, optionally only above an amount
- Light and dark theme
- Self-updates from signed Nostr releases, also on Zapstore
