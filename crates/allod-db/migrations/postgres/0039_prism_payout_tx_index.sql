-- A payout paid inside this node is found again from its outgoing payment, to tell which
-- addresses the money already passed through (a prism must not loop).
CREATE INDEX prism_payouts_out_tx ON prism_payouts (out_tx_id);
