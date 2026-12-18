//! A prism payout as the wallet sees it: which recorded payout it pays, and the note that
//! tells the recipient where the money comes from.

use allod_lnurl::zap::BOLT12_NOTE_PREFIX;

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
