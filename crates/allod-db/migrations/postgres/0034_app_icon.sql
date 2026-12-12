-- A connection's or account's picture, always a file Allod keeps itself:
-- `/api/avatars/<sha256>.<ext>`, in `{data_dir}/avatars/`. Pictures are fetched once
-- (or uploaded) and never loaded from another site by the browser, which would tell that
-- site when the owner looks and let it swap the picture later. NULL: none, and the UI
-- draws its usual symbol (for an account, the Nostr profile picture of its NIP-05 name).
ALTER TABLE apps ADD COLUMN icon TEXT;
-- The https URL the app named for its icon (NWC-08 `icon`, `create_connection`'s `icon`
-- or `metadata.icon`) when `icon` was fetched from there; NULL when the owner chose it.
ALTER TABLE apps ADD COLUMN icon_from TEXT;
