-- Connections belong to a wallet: Main (`account_id IS NULL`) or an account. An account
-- row (`kind = 'account'`) is the wallet: ledger account `wallet:app:<id>`, names,
-- addresses and statement; its `account_id` is its own id. Every other row is a
-- connection, and `account_id` names the account it spends from and is credited to.
--
-- No money moves and no row changes id:
-- - an account keeps its row; the key it already had stays its first connection
--   (an account made later may have no key of its own: `wallet_pubkey IS NULL`);
-- - an isolated connection becomes an account (same id, so the same ledger wallet),
--   holding that one connection with its scopes, budget, expiry and relays unchanged;
-- - every other connection belongs to Main.
ALTER TABLE apps ADD COLUMN account_id INTEGER REFERENCES apps (id);
UPDATE apps SET kind = 'account' WHERE isolated = TRUE;
UPDATE apps SET account_id = id WHERE kind = 'account';
CREATE INDEX apps_account ON apps (account_id);
ALTER TABLE apps DROP COLUMN isolated;
