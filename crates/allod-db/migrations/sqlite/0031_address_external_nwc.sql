-- An address paid by another wallet over Nostr Wallet Connect: its link is a secret file
-- (`ln_address_<id>_nwc`), and app_id stays NULL without meaning Main.
ALTER TABLE ln_addresses ADD COLUMN external_nwc BOOLEAN NOT NULL DEFAULT FALSE;

-- Invoices the other wallet made for such an address: LUD-21 answers only for these, and
-- a zap's (zap_request set) is watched until paid, then its NIP-57 receipt is published.
CREATE TABLE external_invoices (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    address_id       BIGINT NOT NULL,
    payment_hash     TEXT NOT NULL,
    invoice          TEXT NOT NULL,
    amount_msat      BIGINT NOT NULL,
    description_hash TEXT NOT NULL,
    zap_request      TEXT,
    created_at       BIGINT NOT NULL,
    expires_at       BIGINT NOT NULL,
    next_check_at    BIGINT NOT NULL,
    settled_at       BIGINT,
    preimage         TEXT,
    zap_receipt      TEXT,
    UNIQUE (address_id, payment_hash)
);
CREATE INDEX external_invoices_watch ON external_invoices (settled_at, next_check_at);
