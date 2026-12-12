-- What a liquidity order commits to, for the owner to see before paying: the seller's
-- routing fee caps for the lease (`lease_blocks` holds its length), and when the order's
-- invoice expires.
ALTER TABLE liquidity_orders ADD COLUMN fee_rate_cap_ppm BIGINT;
ALTER TABLE liquidity_orders ADD COLUMN base_fee_cap_sat BIGINT;
ALTER TABLE liquidity_orders ADD COLUMN invoice_expires_at BIGINT;
