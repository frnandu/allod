-- The Nostr identity an account is for (the owner links it: an npub, nprofile or NIP-05
-- address, kept as a hex key). Never sent to apps.
ALTER TABLE apps ADD COLUMN nostr_pubkey TEXT;
-- That identity's profile picture, fetched once and kept like `icon`
-- (`/api/avatars/<sha256>.<ext>`), and the URL it came from, so a changed profile
-- picture is fetched again.
ALTER TABLE apps ADD COLUMN nostr_icon TEXT;
ALTER TABLE apps ADD COLUMN nostr_icon_from TEXT;
