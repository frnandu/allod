-- Whether a split passes on what the payer wrote to this address. Off unless the owner
-- turns it on: the payer wrote to the address, not to the split's recipient.
ALTER TABLE prism_splits ADD COLUMN include_message BOOLEAN NOT NULL DEFAULT FALSE;
