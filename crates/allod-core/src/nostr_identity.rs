//! The Nostr identity an account is for. The owner gives an npub, an nprofile, a hex key
//! or a NIP-05 address (on any domain); Allod keeps only the hex key.

use nostr::prelude::*;

use crate::apps::public_client;

/// What the owner typed, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identity {
    /// A key (hex), from hex, `npub1…`, `nprofile1…` or a `nostr:` URI of one.
    Key(String),
    /// A NIP-05 address, lower case: still to be looked up.
    Nip05 { name: String, domain: String },
}

/// Reads an npub, nprofile, hex key or NIP-05 address (`name@domain`; `_@domain` for a
/// domain's own name). `nostr:` in front is ignored.
pub fn parse(input: &str) -> Result<Identity, String> {
    let t = input.trim();
    let t = t.strip_prefix("nostr:").unwrap_or(t);
    if t.is_empty() {
        return Err("give an npub, an nprofile or a NIP-05 address (name@domain)".into());
    }
    if t.starts_with("nprofile1") {
        return Nip19Profile::from_bech32(t)
            .map(|p| Identity::Key(p.public_key.to_hex()))
            .map_err(|_| "not a valid nprofile".into());
    }
    if let Some((name, domain)) = t.split_once('@') {
        let name = if name.is_empty() { "_" } else { name }.to_ascii_lowercase();
        let domain = domain.trim_end_matches('.').to_ascii_lowercase();
        let name_ok = name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
        let domain_ok = domain.contains('.')
            && domain.len() <= 253
            && domain.split('.').all(|l| {
                !l.is_empty()
                    && l.len() <= 63
                    && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            });
        if !name_ok || name.len() > 64 || !domain_ok {
            return Err("not a valid NIP-05 address (name@domain)".into());
        }
        return Ok(Identity::Nip05 { name, domain });
    }
    PublicKey::parse(t)
        .map(|k| Identity::Key(k.to_hex()))
        .map_err(|_| "not an npub, nprofile, hex key or NIP-05 address".into())
}

/// Looks up a NIP-05 address at its domain (`/.well-known/nostr.json`), from the node:
/// public https hosts only, no redirects (NIP-05 says to ignore them), 5 s, 64 KiB.
pub async fn fetch_nip05(name: &str, domain: &str, allow_local: bool) -> Result<String, String> {
    let scheme = if allow_local { "http" } else { "https" };
    let url = format!("{scheme}://{domain}/.well-known/nostr.json?name={name}");
    let url = crate::apps::app_icon(Some(&url), allow_local)
        .ok_or_else(|| format!("{domain} is not a public domain"))?;
    let unreachable = |e: String| format!("{domain} did not answer for {name}: {e}");
    let mut resp = public_client(allow_local, 0)?
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|e| unreachable(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(unreachable(format!("HTTP {}", resp.status().as_u16())));
    }
    const MAX: usize = 64 * 1024;
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| unreachable(e.to_string()))? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX {
            return Err(unreachable("answer too large".into()));
        }
    }
    names_lookup(&body, name).ok_or_else(|| format!("{name}@{domain} is not a Nostr name"))
}

/// The key `name` has in a `nostr.json` document.
pub fn names_lookup(body: &[u8], name: &str) -> Option<String> {
    let doc: serde_json::Value = serde_json::from_slice(body).ok()?;
    let names = doc.get("names")?.as_object()?;
    let key = names.iter().find(|(k, _)| k.eq_ignore_ascii_case(name))?.1.as_str()?;
    PublicKey::from_hex(key).ok().map(|k| k.to_hex())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX: &str = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";

    #[test]
    fn reads_every_way_to_name_a_profile() {
        let npub = PublicKey::from_hex(HEX).unwrap().to_bech32().unwrap();
        for input in [HEX.to_string(), npub.clone(), format!("nostr:{npub}"), format!("  {npub} ")]
        {
            assert_eq!(parse(&input), Ok(Identity::Key(HEX.into())), "{input}");
        }
        let nprofile = Nip19Profile::new(
            PublicKey::from_hex(HEX).unwrap(),
            [RelayUrl::parse("wss://relay.example").unwrap()],
        )
        .to_bech32()
        .unwrap();
        assert_eq!(parse(&nprofile), Ok(Identity::Key(HEX.into())));
        assert_eq!(
            parse("Alice@Example.COM"),
            Ok(Identity::Nip05 { name: "alice".into(), domain: "example.com".into() })
        );
        assert_eq!(
            parse("@example.com"),
            Ok(Identity::Nip05 { name: "_".into(), domain: "example.com".into() })
        );
        for bad in [
            "",
            "npub1nope",
            "a b@example.com",
            "alice@localhost",
            "alice@exa mple.com",
            "x@../etc",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn finds_a_name_in_nostr_json() {
        let body = format!(r#"{{"names":{{"Alice":"{HEX}","bob":"zz"}}}}"#);
        assert_eq!(names_lookup(body.as_bytes(), "alice").as_deref(), Some(HEX));
        assert_eq!(names_lookup(body.as_bytes(), "bob"), None);
        assert_eq!(names_lookup(body.as_bytes(), "carol"), None);
        assert_eq!(names_lookup(b"not json", "alice"), None);
    }
}
