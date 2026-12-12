-- Inbound channels bought from a liquidity marketplace (Amboss Magma): one row per order.
-- Main or another wallet pays the order's invoice (a hold invoice the seller settles only
-- once the channel is open); Main's payment lives in `transactions` like any other.
CREATE TABLE liquidity_orders (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    provider         TEXT NOT NULL,              -- magma
    -- Sent with the order, so a retried request never orders twice.
    idempotency_key  TEXT NOT NULL UNIQUE,
    -- The provider's id for the order (Magma: transaction_id).
    order_id         TEXT,
    -- pubkey@host:port the seller connects to.
    connection_uri   TEXT NOT NULL,
    private          BOOLEAN NOT NULL,
    usd_cents        BIGINT NOT NULL,
    -- Inbound size expected at order time, and as the provider reports it.
    est_size_sat     BIGINT NOT NULL,
    size_sat         BIGINT,
    invoice          TEXT,
    invoice_sat      BIGINT,
    -- transactions.public_id of Main's payment.
    payment_tx       TEXT,
    -- Who paid: main (payment_tx), or external (another wallet; Magma saw it held).
    paid_from        TEXT,
    -- ordering | awaiting_payment | paying | paid | open | failed | canceled | expired
    state            TEXT NOT NULL,
    -- The provider's own order and payment states.
    provider_status  TEXT,
    payment_status   TEXT,
    seller_pubkey    TEXT,
    seller_alias     TEXT,
    provider_channel TEXT,
    -- The channel on this node, once matched.
    user_channel_id  TEXT,
    -- Blocks the seller keeps the channel open at least.
    lease_blocks     BIGINT,
    error            TEXT,
    next_check_at    BIGINT NOT NULL DEFAULT 0,
    paid_at          BIGINT,
    opened_at        BIGINT,
    created_at       BIGINT NOT NULL,
    updated_at       BIGINT NOT NULL
);
CREATE INDEX liquidity_orders_due ON liquidity_orders (state, next_check_at);
