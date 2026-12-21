//! Which bitcoind the funding checks ask: the Bitcoin node the owner chose in Settings, read
//! from a file Allod keeps (`ALLOD_GOSSIP_BITCOIND_SOURCE`), else the stack's default
//! (`ALLOD_GOSSIP_BITCOIND_URL`), also when the choice is an Esplora server, which cannot
//! answer these questions. The file has the format of `chain-source.json`
//! (`allod-core/src/chain_source.rs`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::verify::{Auth, Bitcoind};

const WATCH_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
struct Choice {
    kind: String,
    rpc_address: Option<String>,
    rpc_user: Option<String>,
    rpc_password: Option<String>,
    rpc_token: Option<String>,
}

/// A bitcoind and how to sign in to it.
#[derive(Clone, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    pub auth: Auth,
}

impl Source {
    pub fn client(&self) -> Bitcoind {
        Bitcoind::new(self.url.clone(), self.auth.clone())
    }
}

/// The chosen bitcoind; `None` for the default, or when the file is missing or incomplete.
pub fn chosen(file: &Path) -> Option<Source> {
    let choice: Choice = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    if choice.kind != "bitcoind" {
        return None;
    }
    let set = |s: Option<String>| s.filter(|s| !s.is_empty());
    let address = set(choice.rpc_address)?;
    let auth = match set(choice.rpc_token) {
        Some(token) => Auth::Token(token),
        None => Auth::Basic(set(choice.rpc_user)?, set(choice.rpc_password)?),
    };
    Some(Source { url: format!("http://{address}"), auth })
}

/// Returns once the file names another bitcoind than `current`.
pub async fn changed(file: PathBuf, current: Option<Source>) {
    while chosen(&file) == current {
        tokio::time::sleep(WATCH_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_chosen_bitcoind() {
        let dir = std::env::temp_dir().join(format!("allod-gossip-source-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bitcoind.json");
        let read = |text: &str| {
            std::fs::write(&file, text).unwrap();
            chosen(&file).map(|s| (s.url, s.auth))
        };
        assert!(chosen(&dir.join("missing.json")).is_none());
        let url = "http://10.0.0.2:18332".to_string();
        assert_eq!(
            read(
                r#"{"kind":"bitcoind","rpc_address":"10.0.0.2:18332","rpc_user":"u","rpc_password":"p","id":"1"}"#
            ),
            Some((url.clone(), Auth::Basic("u".into(), "p".into())))
        );
        assert_eq!(
            read(r#"{"kind":"bitcoind","rpc_address":"10.0.0.2:18332","rpc_token":"ab"}"#),
            Some((url, Auth::Token("ab".into())))
        );
        for default in [
            r#"{"kind":"default"}"#,
            r#"{"kind":"esplora","url":"https://example.org"}"#,
            r#"{"kind":"bitcoind","rpc_address":"10.0.0.2:18332","rpc_user":"u"}"#,
            "{",
        ] {
            assert_eq!(read(default), None, "{default}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
