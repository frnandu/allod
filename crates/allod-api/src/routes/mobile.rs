//! Where to get the Allod wallet app for Android: its Zapstore page and the APK of its
//! newest release, read from Nostr like the installer reads the server's releases
//! (`allod_core::release`). Only events signed by the release key count, so a relay
//! cannot point the owner at another file.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use axum::Json;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use allod_core::release::{self, Query, ALLOD_PUBLISHER};

use crate::auth::Auth;

/// Application identifier of the Android (and desktop) app (`scripts/publish-app.sh`).
const APP: &str = "me.allod";
/// The app's page on Zapstore.
const ZAPSTORE_URL: &str = "https://zapstore.dev/apps/me.allod";
/// The install steps on the website, for when the relays do not answer.
const WEBSITE_URL: &str = "https://allod.me/#android";
/// Relays `scripts/publish-app.sh` publishes the app to. Not the installer's list: a relay
/// without the app (nos.lol) holds the answer until its timeout.
const RELAYS: &[&str] =
    &["wss://relay.ditto.pub", "wss://relay.primal.net", "wss://relay.zapstore.dev"];
/// A release found is kept this long: app releases are rare.
const FRESH: Duration = Duration::from_secs(6 * 3600);
/// A failed lookup is not repeated before this.
const RETRY: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
struct Found {
    at: Instant,
    apk: Result<Value, String>,
}

fn cache() -> &'static Mutex<Option<Found>> {
    static CACHE: OnceLock<Mutex<Option<Found>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// `GET /api/mobile-app`: `{zapstore_url, website_url, apk}`, where `apk` is
/// `{version, filename, url, sha256, size}` of the newest release's APK, or `null` with an
/// `error` when the relays did not give one. Asked only when the owner opens the dialog,
/// then cached; requests during a lookup wait for it.
pub async fn get(_auth: Auth) -> Json<Value> {
    let mut slot = cache().lock().await;
    let stale = match &*slot {
        Some(f) => f.at.elapsed() > if f.apk.is_ok() { FRESH } else { RETRY },
        None => true,
    };
    if stale {
        let apk = lookup().await;
        if let Err(e) = &apk {
            tracing::warn!(error = %e, "android app release lookup");
        }
        *slot = Some(Found { at: Instant::now(), apk });
    }
    let found = slot.clone().expect("filled above");
    drop(slot);
    let (apk, error) = match found.apk {
        Ok(v) => (v, None),
        Err(e) => (Value::Null, Some(e)),
    };
    Json(json!({
        "zapstore_url": ZAPSTORE_URL,
        "website_url": WEBSITE_URL,
        "apk": apk,
        "error": error,
    }))
}

async fn lookup() -> Result<Value, String> {
    let q = Query {
        publisher: nostr::prelude::PublicKey::from_hex(ALLOD_PUBLISHER)
            .map_err(|e| e.to_string())?,
        app: APP.into(),
        channel: "main".into(),
        version: None,
    };
    let relays: Vec<String> = RELAYS.iter().map(|r| r.to_string()).collect();
    let (rel, servers) = release::find(&q, &relays).await?;
    apk_of(&rel, &servers).ok_or_else(|| format!("release {} has no APK", rel.version))
}

/// The release's APK with the URL to download it from: its own first, else a Blossom server.
fn apk_of(rel: &release::Release, servers: &[String]) -> Option<Value> {
    let asset = rel.assets.iter().find(|a| a.filename.to_ascii_lowercase().ends_with(".apk"))?;
    let url = release::candidate_urls(asset, servers).into_iter().next()?;
    Some(json!({
        "version": rel.version,
        "filename": asset.filename,
        "url": url,
        "sha256": asset.sha256,
        "size": asset.size,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use release::{Asset, Release};

    fn rel(assets: Vec<Asset>) -> Release {
        Release {
            id: nostr::prelude::EventId::from_byte_array([0; 32]),
            version: "0.5.1".into(),
            channel: "main".into(),
            commit: None,
            assets,
            events: Vec::new(),
        }
    }

    fn asset(name: &str, urls: &[&str]) -> Asset {
        Asset {
            filename: name.into(),
            sha256: "ab".repeat(32),
            size: Some(42),
            urls: urls.iter().map(|u| u.to_string()).collect(),
        }
    }

    #[test]
    fn picks_the_apk_and_its_own_url() {
        let r = rel(vec![
            asset("allod-desktop_0.5.1_amd64.deb", &["https://b.example/deb"]),
            asset("allod-android-0.5.1.apk", &["https://b.example/apk"]),
        ]);
        let v = apk_of(&r, &["https://srv.example".into()]).unwrap();
        assert_eq!(v["filename"], "allod-android-0.5.1.apk");
        assert_eq!(v["url"], "https://b.example/apk");
        assert_eq!(v["version"], "0.5.1");
        assert_eq!(v["size"], 42);
    }

    #[test]
    fn falls_back_to_a_blossom_server() {
        let r = rel(vec![asset("allod-android-0.5.1.apk", &[])]);
        let v = apk_of(&r, &["https://srv.example/".into()]).unwrap();
        assert_eq!(v["url"], format!("https://srv.example/{}", "ab".repeat(32)));
    }

    #[test]
    fn no_apk_no_answer() {
        let r = rel(vec![asset("allod-desktop_0.5.1_amd64.deb", &["https://b.example/deb"])]);
        assert!(apk_of(&r, &[]).is_none());
    }
}
