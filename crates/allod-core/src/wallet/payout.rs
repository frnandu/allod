//! A prism payout as the wallet sees it: which recorded payout it pays, the note that tells
//! the recipient where the money comes from, and payouts to our own addresses, which move
//! between balances without touching the network.

use allod_lnurl::zap::BOLT12_NOTE_PREFIX;
use serde_json::json;
use sqlx::{AnyConnection, Row};

use super::store::{self, NewTx, Tx};
use super::{
    accounts, budget, ledger, msat, now, random_preimage, sha256_hex, PayRequest, Wallet,
    WalletError,
};

/// The longest note sent with a payout: what Activity shows of a comment.
pub const NOTE_MAX_CHARS: usize = 280;
/// A payer's message cut shorter than this says nothing, so it is left out instead.
const MIN_MESSAGE_CHARS: usize = 12;

/// One attempt at a recorded prism payout.
#[derive(Debug, Clone)]
pub struct PrismAttempt {
    pub payout_id: i64,
    pub attempt: i64,
    pub note: PayoutNote,
}

/// What the recipient of a payout is told. It is a courtesy: it is shortened or left out
/// wherever it does not fit, and never makes a payout fail.
#[derive(Debug, Clone)]
pub struct PayoutNote {
    origin: String,
    message: Option<String>,
}

impl PayoutNote {
    /// `origin`: the address whose payment is split. `message`: what its payer wrote, when
    /// the owner passes that on.
    pub fn new(origin: String, message: Option<&str>) -> Self {
        let message = message
            .map(|m| {
                let m: String = m.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
                m.split_whitespace().collect::<Vec<_>>().join(" ")
            })
            // The note of a BOLT12 zap is a reference to a Nostr event, not a message.
            .filter(|m| !m.is_empty() && !m.starts_with(BOLT12_NOTE_PREFIX));
        Self { origin, message }
    }

    /// The note in at most `max_chars`: the payer's message is shortened first, then left
    /// out. `None`: not even the origin fits.
    pub fn fit(&self, max_chars: usize) -> Option<String> {
        let max_chars = max_chars.min(NOTE_MAX_CHARS);
        let origin = format!("Split from {}", self.origin);
        let left = max_chars.checked_sub(origin.chars().count())?;
        let Some(message) = &self.message else { return Some(origin) };
        // `: "` and `"` around the message.
        let room = left.saturating_sub(4);
        if message.chars().count() <= room {
            return Some(format!("{origin}: \"{message}\""));
        }
        if room < MIN_MESSAGE_CHARS {
            return Some(origin);
        }
        let cut: String = message.chars().take(room - 1).collect();
        Some(format!("{origin}: \"{}…\"", cut.trim_end()))
    }
}

/// Refuses a payout whose money already passed through `address_id`: it would be split
/// there again, and again. Every payout made inside this node is followed back, payment by
/// payment, so the loop is seen whatever names its destinations go by. Inside one payment's
/// chain an address is paid at most once, which also bounds how long the chain gets.
pub(super) async fn refuse_loop(
    conn: &mut AnyConnection,
    prism: &PrismAttempt,
    address_id: i64,
) -> Result<(), WalletError> {
    let passed: i64 = sqlx::query_scalar(
        "WITH RECURSIVE lineage (address_id, incoming_tx_id) AS ( \
             SELECT address_id, incoming_tx_id FROM prism_payouts WHERE id = $1 \
             UNION \
             SELECT p.address_id, p.incoming_tx_id FROM lineage l \
             JOIN transactions i ON i.id = l.incoming_tx_id \
             JOIN prism_payouts p ON p.out_tx_id = i.counterpart_tx_id \
         ) SELECT COUNT(*) FROM lineage WHERE address_id = $2",
    )
    .bind(prism.payout_id)
    .bind(address_id)
    .fetch_one(&mut *conn)
    .await?;
    if passed > 0 {
        return Err(WalletError::BadRequest(
            "this split leads back to an address the payment already passed through; it was \
             not sent to avoid a loop"
                .into(),
        ));
    }
    Ok(())
}

impl Wallet {
    /// Pays a prism payout to one of our own addresses: a ledger transfer between the two
    /// balances (which may be the same one), with no invoice, no fee and no lookup of the
    /// address's public name. The receiving side names the address, so a prism there splits
    /// it in turn.
    pub(crate) async fn pay_own_address(
        &self,
        req: PayRequest,
        address_id: i64,
    ) -> Result<Tx, WalletError> {
        let prism = req
            .prism_attempt
            .as_ref()
            .ok_or_else(|| WalletError::Internal("not a prism payout".into()))?;
        let amount = req
            .amount_msat
            .filter(|a| *a > 0)
            .ok_or_else(|| WalletError::BadRequest("a payout needs an amount".into()))?;
        let a = msat(amount)?;
        let note = prism.note.fit(NOTE_MAX_CHARS);
        let preimage = random_preimage();
        let hash = sha256_hex(&hex::decode(&preimage).unwrap_or_default());
        let t = now();
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        // Read under the lock: the owner may have pointed the address elsewhere meanwhile.
        let row = sqlx::query(
            "SELECT a.username, d.name, a.app_id, \
             CAST(a.external_nwc AS INTEGER) AS external_nwc \
             FROM ln_addresses a JOIN domains d ON d.id = a.domain_id WHERE a.id = $1",
        )
        .bind(address_id)
        .fetch_optional(&mut *dbtx)
        .await?
        .ok_or(WalletError::NotFound)?;
        let address = format!("{}@{}", row.try_get::<String, _>(0)?, row.try_get::<String, _>(1)?);
        let to: Option<i64> = row.try_get(2)?;
        if row.try_get::<i64, _>(3)? != 0 {
            return Err(WalletError::BadRequest(format!("{address} is paid by another wallet")));
        }
        if let Some(id) = to {
            if accounts::closed_at(&mut dbtx, id).await?.is_some() {
                return Err(WalletError::BadRequest(format!("the account of {address} is closed")));
            }
        }
        refuse_loop(&mut dbtx, prism, address_id).await?;
        let payer = Self::wallet_code(&mut dbtx, req.app_id).await?;
        let receiver = Self::wallet_code(&mut dbtx, to).await?;
        budget::check(&mut dbtx, req.app_id, a, t, self.postgres()).await?;
        if ledger::balance_locked(&mut dbtx, &payer, self.postgres()).await? < a {
            return Err(WalletError::InsufficientBalance);
        }
        let mut sent = json!({"recipient_data": {"identifier": address}});
        let mut received = json!({"lightning_address": address, "ln_address_id": address_id});
        if let Some(note) = &note {
            sent["comment"] = json!(note);
            received["comment"] = json!(note);
        }
        let base = NewTx {
            payment_type: "internal",
            state: "SETTLED",
            amount_msat: a,
            payment_hash: Some(hash),
            preimage: Some(preimage),
            description: format!("Payment to {address}"),
            self_payment: true,
            settled_at: Some(t),
            ..Default::default()
        };
        let out = store::insert(
            &mut dbtx,
            &NewTx {
                app_id: req.app_id,
                direction: "outgoing",
                metadata: Some(sent.to_string()),
                ..base.clone()
            },
            t,
        )
        .await?;
        self.bind_prism_payout(&mut dbtx, &req, &out).await?;
        let inc = store::insert(
            &mut dbtx,
            &NewTx {
                app_id: to,
                ln_address_id: Some(address_id),
                direction: "incoming",
                // As for a comment on an LNURL payment: wallet apps show the description.
                description: note.unwrap_or_else(|| base.description.clone()),
                metadata: Some(received.to_string()),
                ..base
            },
            t,
        )
        .await?;
        for (tx, other) in [(out.id, inc.id), (inc.id, out.id)] {
            sqlx::query("UPDATE transactions SET counterpart_tx_id = $1 WHERE id = $2")
                .bind(other)
                .bind(tx)
                .execute(&mut *dbtx)
                .await?;
        }
        ledger::post(
            &mut dbtx,
            "transfer",
            Some(out.id),
            "prism split",
            &[(&payer, -a), (&receiver, a)],
            t,
        )
        .await?;
        let out = store::by_id(&mut dbtx, out.id).await?.ok_or(WalletError::NotFound)?;
        let inc = store::by_id(&mut dbtx, inc.id).await?.ok_or(WalletError::NotFound)?;
        dbtx.commit().await?;
        self.notify(&out);
        self.notify(&inc);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(message: Option<&str>) -> PayoutNote {
        PayoutNote::new("sats@example.com".into(), message)
    }

    #[test]
    fn says_where_the_split_comes_from() {
        assert_eq!(note(None).fit(255).as_deref(), Some("Split from sats@example.com"));
        assert_eq!(
            note(Some(" Great\n episode!\u{7} ")).fit(255).as_deref(),
            Some("Split from sats@example.com: \"Great episode!\"")
        );
        assert_eq!(note(Some(" \n ")).fit(255).as_deref(), Some("Split from sats@example.com"));
        let zap = format!("{BOLT12_NOTE_PREFIX}abcd");
        assert_eq!(note(Some(&zap)).fit(255).as_deref(), Some("Split from sats@example.com"));
    }

    #[test]
    fn fits_what_the_recipient_takes() {
        // The origin alone is 27 characters.
        assert_eq!(note(None).fit(0), None);
        assert_eq!(note(Some("hello")).fit(26), None);
        assert_eq!(note(Some("hello")).fit(27).as_deref(), Some("Split from sats@example.com"));
        assert_eq!(note(Some("hello")).fit(35).as_deref(), Some("Split from sats@example.com"));
        assert_eq!(
            note(Some("hello")).fit(36).as_deref(),
            Some("Split from sats@example.com: \"hello\"")
        );
        // Counted in characters, not bytes, at every length.
        let long = "₿🎉é ".repeat(200);
        for max in 27..=400 {
            let n = note(Some(&long)).fit(max).unwrap();
            assert!(n.chars().count() <= max.min(NOTE_MAX_CHARS), "{max}: {n}");
        }
        assert!(note(Some(&long)).fit(100).unwrap().ends_with("…\""));
    }
}
