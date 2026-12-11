//! Publishing one event to several relays without waiting for the slowest of them.

use std::collections::HashSet;

use nostr_sdk::prelude::*;
use tokio::task::JoinSet;

/// Sends `event` to every relay of `relays` that the client holds, all at once, and returns
/// as soon as one of them accepts it. A relay that is down or slow to answer would otherwise
/// hold the caller for rust-nostr's whole `OK` timeout (10 s) on every event. The other
/// sends finish in the background, so each reachable relay still gets the event.
///
/// Relays the client does not hold are skipped: naming one fails the whole send, which
/// would keep the event from the relays that work. False when no relay accepted it.
pub(crate) async fn send_first_ok(client: &Client, relays: &[String], event: &Event) -> bool {
    let (accepted, mut rest) = start(client, relays, event).await;
    rest.detach_all();
    accepted
}

/// [`send_first_ok`] for a short-lived client: disconnects it once every send has ended.
pub(crate) async fn send_first_ok_then_disconnect(
    client: &Client,
    relays: &[String],
    event: &Event,
) -> bool {
    let (accepted, mut rest) = start(client, relays, event).await;
    let client = client.clone();
    tokio::spawn(async move {
        while rest.join_next().await.is_some() {}
        client.disconnect().await;
    });
    accepted
}

async fn start(client: &Client, relays: &[String], event: &Event) -> (bool, JoinSet<bool>) {
    let mut sends = JoinSet::new();
    let mut seen: HashSet<RelayUrl> = HashSet::new();
    for r in relays {
        let Ok(url) = RelayUrl::parse(r) else {
            tracing::debug!(relay = %r, "NWC: invalid relay URL skipped");
            continue;
        };
        if !seen.insert(url.clone()) {
            continue;
        }
        if !matches!(client.relay(&url).await, Ok(Some(_))) {
            tracing::debug!(relay = %url, "NWC: relay not connected here, skipped");
            continue;
        }
        let client = client.clone();
        let event = event.clone();
        sends.spawn(async move {
            match client.send_event(&event).to([url.clone()]).await {
                Ok(out) if !out.success.is_empty() => true,
                Ok(out) => {
                    tracing::debug!(relay = %url, failed = ?out.failed, "NWC: relay refused an event");
                    false
                }
                Err(e) => {
                    tracing::debug!(relay = %url, error = %e, "NWC: relay send failed");
                    false
                }
            }
        });
    }
    let mut accepted = false;
    while let Some(r) = sends.join_next().await {
        if matches!(r, Ok(true)) {
            accepted = true;
            break;
        }
    }
    (accepted, sends)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use nostr_sdk::local_relay::LocalRelayBuilder;

    use super::*;

    /// A relay that accepts the TCP connection and then never answers: the WebSocket
    /// handshake hangs, so rust-nostr queues the event and waits for an `OK` that never comes.
    async fn black_hole() -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        (url, task)
    }

    #[tokio::test]
    async fn one_dead_relay_does_not_hold_up_the_send() {
        let relay = LocalRelayBuilder::default().build();
        relay.run().await.unwrap();
        let good = relay.url().await.to_string();
        let (dead, _hole) = black_hole().await;

        let client = crate::relay_egress::client(true);
        client.add_relay(good.as_str()).await.unwrap();
        client.add_relay(dead.as_str()).await.unwrap();
        client.connect().await;
        client
            .relay(good.as_str())
            .await
            .unwrap()
            .unwrap()
            .wait_for_connection(Duration::from_secs(5))
            .await;

        let event = EventBuilder::new(Kind::TextNote, "hi").finalize(&Keys::generate()).unwrap();
        let started = Instant::now();
        let relays = vec![dead.clone(), good.clone(), "wss://not-added.example".to_string()];
        assert!(send_first_ok(&client, &relays, &event).await);
        assert!(started.elapsed() < Duration::from_secs(5), "took {:?}", started.elapsed());
    }

    #[tokio::test]
    async fn false_when_no_relay_takes_it() {
        let (dead, _hole) = black_hole().await;
        let client = crate::relay_egress::client(true);
        client.add_relay(dead.as_str()).await.unwrap();
        client.connect().await;
        let event = EventBuilder::new(Kind::TextNote, "hi").finalize(&Keys::generate()).unwrap();
        assert!(!send_first_ok(&client, &[dead, "wss://not-added.example".into()], &event).await);
    }
}
