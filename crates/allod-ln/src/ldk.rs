//! ldk-server implementation of [`LightningBackend`] (SPEC §5.2) and the event hub (§5.3).

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use ldk_server_client::client::LdkServerClient;
use ldk_server_client::error::{LdkServerError, LdkServerErrorCode};
use ldk_server_client::ldk_server_grpc::api::*;
use ldk_server_client::ldk_server_grpc::events::{event_envelope, EventEnvelope};
use ldk_server_client::ldk_server_grpc::types as t;
use rand::Rng;
use tokio::sync::broadcast;

use crate::backend::{BackendError, BackendResult, LightningBackend};
use crate::types::*;
use crate::{LdkServerConfig, NodeInfo};
use allod_types::{Network, NodeSummary};

/// TLV type of the BOLT12 `invreq_payer_note`.
const INVREQ_PAYER_NOTE_TLV: u64 = 89;

const UNARY_TIMEOUT: Duration = Duration::from_secs(30);
const SEND_TIMEOUT: Duration = Duration::from_secs(60);

fn map_err(e: LdkServerError) -> BackendError {
    match e.error_code {
        LdkServerErrorCode::InvalidRequestError => BackendError::InvalidRequest(e.message),
        LdkServerErrorCode::AuthError | LdkServerErrorCode::AuthorizationError => {
            BackendError::Permission(e.message)
        }
        LdkServerErrorCode::LightningError => BackendError::Lightning(e.message),
        LdkServerErrorCode::InternalServerError | LdkServerErrorCode::InternalError => {
            BackendError::Unavailable(e.message)
        }
    }
}

/// What ldk-server answers when more than two request bodies arrive at once from one IP
/// address (`MAX_BODY_READS_PER_PEER` in its `service.rs`), as its client reports it. All of
/// Allod's calls share one address, so a few at a time are enough.
const BUSY_MESSAGE: &str = "gRPC stream became unavailable: Too many concurrent requests";
/// Attempts per call, including the first, while ldk-server answers [`BUSY_MESSAGE`].
const BUSY_ATTEMPTS: u32 = 12;
const BUSY_BACKOFF_MIN: Duration = Duration::from_millis(5);
const BUSY_BACKOFF_MAX: Duration = Duration::from_millis(250);

/// Whether ldk-server turned the request away before reading it. It did nothing then, so any
/// request may be sent again, payments included. Other transport errors leave that unknown.
fn is_busy(e: &LdkServerError) -> bool {
    e.error_code == LdkServerErrorCode::InternalError && e.message == BUSY_MESSAGE
}

/// The wait before retry number `retry` (from 0): doubles up to a maximum, less a random
/// part of up to half, so that calls turned away together do not return together.
fn busy_backoff(retry: u32) -> Duration {
    let full = BUSY_BACKOFF_MIN.saturating_mul(1 << retry.min(16)).min(BUSY_BACKOFF_MAX);
    full.mul_f64(rand::thread_rng().gen_range(0.5..=1.0))
}

/// Sends `request`, again after a short wait while ldk-server is busy ([`is_busy`]). No other
/// failure is retried. `timeout` applies to each attempt.
async fn call<Rq: Clone, T, Fut>(
    timeout: Duration,
    request: Rq,
    send: impl Fn(Rq) -> Fut,
) -> BackendResult<T>
where
    Fut: Future<Output = Result<T, LdkServerError>>,
{
    let mut retry = 0;
    loop {
        match tokio::time::timeout(timeout, send(request.clone())).await {
            Err(_) => return Err(BackendError::Timeout),
            Ok(Err(e)) if is_busy(&e) && retry + 1 < BUSY_ATTEMPTS => {
                tokio::time::sleep(busy_backoff(retry)).await;
                retry += 1;
            }
            Ok(r) => return r.map_err(map_err),
        }
    }
}

/// Client for one ldk-server instance.
#[derive(Clone)]
pub struct LdkServerBackend {
    client: LdkServerClient,
    events: broadcast::Sender<LnEvent>,
    started: Arc<std::sync::Once>,
    /// LSPS2 LSP (`pubkey@host:port`) ldk-server is configured with; `None` disables
    /// JIT receive (SPEC §2.3). Allod mirrors its own setting here, because ldk-server
    /// does not expose its liquidity sources over gRPC.
    lsps2_lsp: Option<String>,
    /// `lsps2.active.json`, where a managed ldk-server's entrypoint reports the LSPs it
    /// started with (`{"lsps": […], "trust_0conf": …}`); when present it wins over
    /// `lsps2_lsp`.
    lsps2_active_file: Option<std::path::PathBuf>,
}

impl LdkServerBackend {
    /// Builds a client. Does not contact the server; call [`LdkServerBackend::start_events`]
    /// to start the event stream.
    pub fn new(config: &LdkServerConfig) -> BackendResult<Self> {
        let client = LdkServerClient::new(
            config.address.clone(),
            config.macaroon_hex.clone(),
            &config.tls_cert_pem,
        )
        .map_err(BackendError::Credentials)?;
        let (events, _) = broadcast::channel(1024);
        Ok(LdkServerBackend {
            client,
            events,
            started: Arc::new(std::sync::Once::new()),
            lsps2_lsp: None,
            lsps2_active_file: None,
        })
    }

    /// Marks an LSPS2 LSP as configured, enabling just-in-time receive.
    pub fn with_lsps2_lsp(mut self, lsp: Option<String>) -> Self {
        self.lsps2_lsp = lsp;
        self
    }

    /// Follows the LSP a managed ldk-server reports it started with (the owner can change
    /// it in Allod's settings), falling back to [`Self::with_lsps2_lsp`] without a report.
    pub fn with_lsps2_active_file(mut self, path: Option<std::path::PathBuf>) -> Self {
        self.lsps2_active_file = path;
        self
    }

    /// Whether an LSPS2 LSP is in use now.
    fn lsps2_configured(&self) -> bool {
        let reported = self.lsps2_active_file.as_ref().and_then(|p| {
            let v: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
            Some(v["lsps"].as_array().is_some_and(|l| !l.is_empty()))
        });
        reported.unwrap_or(self.lsps2_lsp.is_some())
    }

    /// Starts the event stream task once (SPEC §5.3): reconnect with backoff, announce
    /// every (re)connect so callers reconcile missed events.
    pub fn start_events(&self) {
        let this = self.clone();
        self.started.call_once(move || {
            tokio::spawn(async move { this.event_loop().await });
        });
    }

    async fn event_loop(self) {
        let mut backoff = Duration::from_millis(500);
        loop {
            match self.client.subscribe_events().await {
                Ok(mut stream) => {
                    tracing::info!("ldk-server event stream connected");
                    backoff = Duration::from_millis(500);
                    let _ = self.events.send(LnEvent::StreamConnected);
                    while let Some(msg) = stream.next_message().await {
                        match msg {
                            Ok(env) => {
                                if let Some(ev) = convert_event(env) {
                                    let _ = self.events.send(ev);
                                }
                            }
                            Err(e) => {
                                tracing::warn!(error = %e, "ldk-server event stream error");
                                break;
                            }
                        }
                    }
                    tracing::warn!("ldk-server event stream closed");
                }
                Err(e) => tracing::debug!(error = %e, "ldk-server event stream connect failed"),
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    }

    /// Node info subset (used by health checks).
    pub async fn node_info(&self) -> BackendResult<NodeInfo> {
        let resp =
            call(UNARY_TIMEOUT, GetNodeInfoRequest::default(), |r| self.client.get_node_info(r))
                .await?;
        let best = resp.current_best_block.clone().unwrap_or_default();
        let network = match resp.network() {
            t::Network::Bitcoin => Network::Bitcoin,
            t::Network::Testnet => Network::Testnet,
            t::Network::Testnet4 => Network::Testnet4,
            t::Network::Signet => Network::Signet,
            t::Network::Regtest => Network::Regtest,
        };
        Ok(NodeInfo {
            summary: NodeSummary {
                pubkey: resp.node_id.clone(),
                block_height: best.height,
                block_hash: best.block_hash.to_string(),
            },
            network: Some(network),
            alias: resp.node_alias.clone(),
            version: resp.version.clone(),
            listening_addresses: resp.listening_addresses.clone(),
            announcement_addresses: resp.announcement_addresses.clone(),
            node_uris: resp.node_uris.clone(),
            lightning_synced_at: resp.latest_lightning_wallet_sync_timestamp,
            onchain_synced_at: resp.latest_onchain_wallet_sync_timestamp,
        })
    }

    /// Macaroon permissions (`GetPermissions`).
    pub async fn permissions(&self) -> BackendResult<Vec<String>> {
        let resp = call(UNARY_TIMEOUT, GetPermissionsRequest::default(), |r| {
            self.client.get_permissions(r)
        })
        .await?;
        Ok(resp.macaroon.map(|m| m.permissions).unwrap_or_default())
    }

    /// Creates a macaroon and returns its hex token.
    pub async fn create_macaroon(&self, name: &str, permissions: &[&str]) -> BackendResult<String> {
        let req = CreateMacaroonRequest {
            name: name.to_string(),
            permissions: permissions.iter().map(|p| p.to_string()).collect(),
        };
        Ok(call(UNARY_TIMEOUT, req, |r| self.client.create_macaroon(r)).await?.token)
    }

    /// Counts channels (used by health checks).
    pub async fn channel_counts(&self) -> BackendResult<crate::ChannelCounts> {
        let ch = LightningBackend::list_channels(self).await?;
        Ok(crate::ChannelCounts {
            total: ch.len(),
            usable: ch.iter().filter(|c| c.is_usable).count(),
        })
    }
}

fn convert_channel(c: t::Channel) -> Channel {
    let cfg = c.channel_config.clone().unwrap_or_default();
    Channel {
        channel_id: c.channel_id,
        user_channel_id: c.user_channel_id,
        counterparty_node_id: c.counterparty_node_id,
        short_channel_id: c.short_channel_id,
        funding_txid: c.funding_txo.map(|o| o.txid),
        capacity_sat: c.channel_value_sats,
        outbound_capacity_msat: c.outbound_capacity_msat,
        inbound_capacity_msat: c.inbound_capacity_msat,
        is_outbound: c.is_outbound,
        is_channel_ready: c.is_channel_ready,
        is_usable: c.is_usable,
        is_announced: c.is_announced,
        confirmations: c.confirmations,
        confirmations_required: c.confirmations_required,
        fee_base_msat: cfg.forwarding_fee_base_msat,
        fee_ppm: cfg.forwarding_fee_proportional_millionths,
        cltv_expiry_delta: cfg.cltv_expiry_delta,
        force_close_spend_delay: c.force_close_spend_delay,
        reserve_sat: c.unspendable_punishment_reserve.unwrap_or(0),
        counterparty_reserve_sat: c.counterparty_unspendable_punishment_reserve,
        // `option_splice` (BOLT PR #1160), as LDK signals it.
        counterparty_supports_splicing: c.counterparty_features.contains_key(&62)
            || c.counterparty_features.contains_key(&63),
        counterparty_fee_base_msat: c.counterparty_forwarding_info_fee_base_msat,
        counterparty_fee_ppm: c.counterparty_forwarding_info_fee_proportional_millionths,
        counterparty_cltv_expiry_delta: c.counterparty_forwarding_info_cltv_expiry_delta,
    }
}

fn lightning_balance(b: t::LightningBalance) -> Option<BalanceItem> {
    use t::lightning_balance::BalanceType as B;
    let (kind, channel_id, amount) = match b.balance_type? {
        B::ClaimableOnChannelClose(x) => {
            ("claimable_on_channel_close", x.channel_id, x.amount_satoshis)
        }
        B::ClaimableAwaitingConfirmations(x) => {
            ("claimable_awaiting_confirmations", x.channel_id, x.amount_satoshis)
        }
        B::ContentiousClaimable(x) => ("contentious_claimable", x.channel_id, x.amount_satoshis),
        B::MaybeTimeoutClaimableHtlc(x) => {
            ("maybe_timeout_claimable_htlc", x.channel_id, x.amount_satoshis)
        }
        B::MaybePreimageClaimableHtlc(x) => {
            ("maybe_preimage_claimable_htlc", x.channel_id, x.amount_satoshis)
        }
        B::CounterpartyRevokedOutputClaimable(x) => {
            ("counterparty_revoked_output_claimable", x.channel_id, x.amount_satoshis)
        }
    };
    Some(BalanceItem { kind: kind.into(), channel_id: Some(channel_id), amount_sat: amount })
}

fn sweep_balance(b: t::PendingSweepBalance) -> Option<BalanceItem> {
    use t::pending_sweep_balance::BalanceType as B;
    let (kind, channel_id, amount) = match b.balance_type? {
        B::PendingBroadcast(x) => ("pending_broadcast", x.channel_id, x.amount_satoshis),
        B::BroadcastAwaitingConfirmation(x) => {
            ("broadcast_awaiting_confirmation", x.channel_id, x.amount_satoshis)
        }
        B::AwaitingThresholdConfirmations(x) => {
            ("awaiting_threshold_confirmations", x.channel_id, x.amount_satoshis)
        }
    };
    Some(BalanceItem { kind: kind.into(), channel_id, amount_sat: amount })
}

pub(crate) fn convert_payment(p: t::Payment) -> Option<LnPayment> {
    use t::payment_kind::Kind as K;
    let kind = match p.kind.as_ref()?.kind.clone()? {
        K::Onchain(o) => LnPaymentKind::Onchain {
            txid: o.txid,
            confirmed_height: match o.status.and_then(|s| s.status) {
                Some(t::confirmation_status::Status::Confirmed(c)) => Some(c.height),
                _ => None,
            },
        },
        K::Bolt11(b) => LnPaymentKind::Bolt11 {
            payment_hash: b.hash,
            preimage: b.preimage,
            payment_secret: b.secret.map(hex::encode),
        },
        K::Bolt12Offer(b) => LnPaymentKind::Bolt12Offer {
            payment_hash: b.hash,
            preimage: b.preimage,
            offer_id: b.offer_id,
            payer_note: b.payer_note,
            quantity: b.quantity,
            lsp_fee_msat: b.counterparty_skimmed_fee_msat,
        },
        K::Bolt12Refund(b) => {
            LnPaymentKind::Bolt12Refund { payment_hash: b.hash, preimage: b.preimage }
        }
        K::Spontaneous(s) => {
            LnPaymentKind::Spontaneous { payment_hash: s.hash, preimage: s.preimage }
        }
    };
    Some(LnPayment {
        id: p.payment_id.clone(),
        kind,
        direction: if p.direction() == t::PaymentDirection::Inbound {
            Direction::Inbound
        } else {
            Direction::Outbound
        },
        status: match p.status() {
            t::PaymentStatus::Pending => LnStatus::Pending,
            t::PaymentStatus::Succeeded => LnStatus::Succeeded,
            t::PaymentStatus::Failed => LnStatus::Failed,
        },
        amount_msat: p.amount_msat,
        fee_msat: p.fee_paid_msat,
        updated_at: p.latest_update_timestamp,
    })
}

fn convert_event(env: EventEnvelope) -> Option<LnEvent> {
    use event_envelope::Event as E;
    Some(match env.event? {
        E::PaymentReceived(e) => LnEvent::PaymentReceived { payment: convert_payment(e.payment?)? },
        E::PaymentSuccessful(e) => LnEvent::PaymentSuccessful {
            payment: convert_payment(e.payment?)?,
            preimage: e.payment_preimage,
            bolt12_invoice: e.bolt12_invoice,
        },
        E::PaymentFailed(e) => LnEvent::PaymentFailed {
            reason: e.reason.map(|_| format!("{:?}", e.reason())),
            payment: convert_payment(e.payment?)?,
        },
        E::PaymentClaimable(e) => LnEvent::PaymentClaimable {
            claim_deadline: e.claim_deadline,
            claimable_amount_msat: e.claimable_amount_msat,
            payment: convert_payment(e.payment?)?,
        },
        E::PaymentForwarded(_) => LnEvent::PaymentForwarded,
        E::ChannelStateChanged(e) => LnEvent::ChannelStateChanged {
            state: format!("{:?}", e.state()),
            reason: e.reason.clone().map(|r| r.message).filter(|m| !m.trim().is_empty()),
            funding_txid: e.funding_txo.as_deref().and_then(outpoint_txid),
            user_channel_id: Some(e.user_channel_id).filter(|u| !u.is_empty()),
            channel_id: e.channel_id,
            counterparty_node_id: e.counterparty_node_id,
        },
        E::SpliceNegotiated(e) => LnEvent::SpliceNegotiated {
            funding_txid: outpoint_txid(&e.new_funding_txo)?,
            user_channel_id: e.user_channel_id,
        },
        _ => return None,
    })
}

/// The txid of an outpoint `txid:vout`.
fn outpoint_txid(outpoint: &str) -> Option<String> {
    let txid = outpoint.split(':').next()?;
    (txid.len() == 64 && txid.chars().all(|c| c.is_ascii_hexdigit())).then(|| txid.to_string())
}

fn description(d: InvoiceDescription) -> t::Bolt11InvoiceDescription {
    use t::bolt11_invoice_description::Kind;
    t::Bolt11InvoiceDescription {
        kind: Some(match d {
            InvoiceDescription::Direct(s) => Kind::Direct(s),
            InvoiceDescription::Hash(h) => Kind::Hash(h),
        }),
    }
}

fn route_params(max_fee_msat: Option<u64>) -> Option<t::RouteParametersConfig> {
    max_fee_msat.map(|fee| t::RouteParametersConfig {
        max_total_routing_fee_msat: Some(fee),
        max_total_cltv_expiry_delta: ldk_server_client::DEFAULT_MAX_TOTAL_CLTV_EXPIRY_DELTA,
        max_path_count: ldk_server_client::DEFAULT_MAX_PATH_COUNT,
        max_channel_saturation_power_of_half:
            ldk_server_client::DEFAULT_MAX_CHANNEL_SATURATION_POWER_OF_HALF,
    })
}

#[async_trait]
impl LightningBackend for LdkServerBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            bolt12: true,
            hold_invoices: true,
            splicing: true,
            force_close: true,
            jit_receive: self.lsps2_configured(),
            payer_proof: true,
            offer_issuer: false,
            single_use_offers: false,
        }
    }

    fn subscribe(&self) -> broadcast::Receiver<LnEvent> {
        self.start_events();
        self.events.subscribe()
    }

    async fn node_info(&self) -> BackendResult<NodeInfo> {
        LdkServerBackend::node_info(self).await
    }

    async fn graph_stats(&self) -> BackendResult<GraphStats> {
        let (channels, nodes) = tokio::try_join!(
            call(UNARY_TIMEOUT, GraphListChannelsRequest::default(), |r| self
                .client
                .graph_list_channels(r)),
            call(UNARY_TIMEOUT, GraphListNodesRequest::default(), |r| self
                .client
                .graph_list_nodes(r)),
        )?;
        Ok(GraphStats {
            channels: channels.short_channel_ids.len() as u64,
            nodes: nodes.node_ids.len() as u64,
        })
    }

    async fn node_alias(&self, node_id: &str) -> BackendResult<Option<String>> {
        let request = GraphGetNodeRequest { node_id: node_id.to_string() };
        match call(UNARY_TIMEOUT, request, |r| self.client.graph_get_node(r)).await {
            Ok(r) => Ok(r
                .node
                .and_then(|n| n.announcement_info)
                .map(|a| a.alias)
                .filter(|a| !a.is_empty())),
            // Not in the graph (a private peer, or gossip not synced yet).
            Err(BackendError::InvalidRequest(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn node_channel_count(&self, node_id: &str) -> BackendResult<Option<usize>> {
        let request = GraphGetNodeRequest { node_id: node_id.to_string() };
        match call(UNARY_TIMEOUT, request, |r| self.client.graph_get_node(r)).await {
            Ok(r) => Ok(r.node.map(|n| n.channels.len())),
            Err(BackendError::InvalidRequest(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn balances(&self) -> BackendResult<Balances> {
        let r = call(UNARY_TIMEOUT, GetBalancesRequest::default(), |r| self.client.get_balances(r))
            .await?;
        Ok(Balances {
            onchain_total_sat: r.total_onchain_balance_sats,
            onchain_spendable_sat: r.spendable_onchain_balance_sats,
            anchor_reserve_sat: r.total_anchor_channels_reserve_sats,
            lightning_total_sat: r.total_lightning_balance_sats,
            lightning: r.lightning_balances.into_iter().filter_map(lightning_balance).collect(),
            pending_sweeps: r
                .pending_balances_from_channel_closures
                .into_iter()
                .filter_map(sweep_balance)
                .collect(),
        })
    }

    async fn list_channels(&self) -> BackendResult<Vec<Channel>> {
        let r =
            call(UNARY_TIMEOUT, ListChannelsRequest::default(), |r| self.client.list_channels(r))
                .await?;
        Ok(r.channels.into_iter().map(convert_channel).collect())
    }

    async fn open_channel(&self, req: OpenChannelReq) -> BackendResult<String> {
        let amount = match req.amount_sat {
            Some(s) => open_channel_request::Amount::ChannelAmountSats(s),
            None => open_channel_request::Amount::AllFunds(Default::default()),
        };
        let config =
            (req.fee_base_msat.is_some() || req.fee_ppm.is_some()).then(|| t::ChannelConfig {
                forwarding_fee_base_msat: req.fee_base_msat,
                forwarding_fee_proportional_millionths: req.fee_ppm,
                ..Default::default()
            });
        let r = call(
            UNARY_TIMEOUT,
            OpenChannelRequest {
                node_pubkey: req.node_pubkey,
                address: req.address,
                amount: Some(amount),
                push_to_counterparty_msat: req.push_msat,
                channel_config: config,
                announce_channel: req.announce,
                disable_counterparty_reserve: false,
                fee_rate_sat_per_vb: None,
            },
            |r| self.client.open_channel(r),
        )
        .await?;
        Ok(r.user_channel_id)
    }

    async fn close_channel(
        &self,
        user_channel_id: &str,
        counterparty: &str,
        force: bool,
        reason: Option<String>,
    ) -> BackendResult<()> {
        if force {
            call(
                UNARY_TIMEOUT,
                ForceCloseChannelRequest {
                    user_channel_id: user_channel_id.into(),
                    counterparty_node_id: counterparty.into(),
                    force_close_reason: reason,
                },
                |r| self.client.force_close_channel(r),
            )
            .await?;
        } else {
            call(
                UNARY_TIMEOUT,
                CloseChannelRequest {
                    user_channel_id: user_channel_id.into(),
                    counterparty_node_id: counterparty.into(),
                },
                |r| self.client.close_channel(r),
            )
            .await?;
        }
        Ok(())
    }

    async fn update_channel_fees(
        &self,
        user_channel_id: &str,
        counterparty: &str,
        fees: ChannelFees,
    ) -> BackendResult<()> {
        call(
            UNARY_TIMEOUT,
            UpdateChannelConfigRequest {
                user_channel_id: user_channel_id.into(),
                counterparty_node_id: counterparty.into(),
                channel_config: Some(t::ChannelConfig {
                    forwarding_fee_base_msat: fees.fee_base_msat,
                    forwarding_fee_proportional_millionths: fees.fee_ppm,
                    cltv_expiry_delta: fees.cltv_expiry_delta,
                    ..Default::default()
                }),
            },
            |r| self.client.update_channel_config(r),
        )
        .await?;
        Ok(())
    }

    async fn splice_in(
        &self,
        user_channel_id: &str,
        counterparty: &str,
        amount_sat: Option<u64>,
    ) -> BackendResult<()> {
        let amount = match amount_sat {
            Some(a) => splice_in_request::Amount::SpliceAmountSats(a),
            None => splice_in_request::Amount::AllFunds(AllFunds {}),
        };
        call(
            UNARY_TIMEOUT,
            SpliceInRequest {
                user_channel_id: user_channel_id.into(),
                counterparty_node_id: counterparty.into(),
                amount: Some(amount),
                min_fee_rate_sat_per_vb: None,
            },
            |r| self.client.splice_in(r),
        )
        .await?;
        Ok(())
    }

    async fn splice_out(
        &self,
        user_channel_id: &str,
        counterparty: &str,
        address: Option<String>,
        amount_sat: u64,
    ) -> BackendResult<()> {
        call(
            UNARY_TIMEOUT,
            SpliceOutRequest {
                user_channel_id: user_channel_id.into(),
                counterparty_node_id: counterparty.into(),
                address,
                amount: Some(splice_out_request::Amount::SpliceAmountSats(amount_sat)),
                min_fee_rate_sat_per_vb: None,
            },
            |r| self.client.splice_out(r),
        )
        .await?;
        Ok(())
    }

    async fn bump_splice_fee(
        &self,
        user_channel_id: &str,
        counterparty: &str,
    ) -> BackendResult<()> {
        call(
            UNARY_TIMEOUT,
            BumpChannelFundingFeeRequest {
                user_channel_id: user_channel_id.into(),
                counterparty_node_id: counterparty.into(),
                min_fee_rate_sat_per_vb: None,
            },
            |r| self.client.bump_channel_funding_fee(r),
        )
        .await?;
        Ok(())
    }

    async fn list_peers(&self) -> BackendResult<Vec<Peer>> {
        let r =
            call(UNARY_TIMEOUT, ListPeersRequest::default(), |r| self.client.list_peers(r)).await?;
        Ok(r.peers
            .into_iter()
            .map(|p| Peer {
                node_id: p.node_id,
                address: p.address,
                is_persisted: p.is_persisted,
                is_connected: p.is_connected,
            })
            .collect())
    }

    async fn connect_peer(&self, node_id: &str, address: &str, persist: bool) -> BackendResult<()> {
        call(
            UNARY_TIMEOUT,
            ConnectPeerRequest { node_pubkey: node_id.into(), address: address.into(), persist },
            |r| self.client.connect_peer(r),
        )
        .await?;
        Ok(())
    }

    async fn disconnect_peer(&self, node_id: &str) -> BackendResult<()> {
        call(UNARY_TIMEOUT, DisconnectPeerRequest { node_pubkey: node_id.into() }, |r| {
            self.client.disconnect_peer(r)
        })
        .await?;
        Ok(())
    }

    async fn onchain_receive(&self) -> BackendResult<String> {
        Ok(call(UNARY_TIMEOUT, OnchainReceiveRequest::default(), |r| {
            self.client.onchain_receive(r)
        })
        .await?
        .address)
    }

    async fn onchain_send(
        &self,
        address: &str,
        amount: OnchainAmount,
        fee_rate_sat_vb: Option<u64>,
    ) -> BackendResult<String> {
        let amount = match amount {
            OnchainAmount::Sats(s) => onchain_send_request::Amount::AmountSats(s),
            OnchainAmount::All => onchain_send_request::Amount::AllFunds(Default::default()),
        };
        let r = call(
            SEND_TIMEOUT,
            OnchainSendRequest {
                address: address.into(),
                amount: Some(amount),
                fee_rate_sat_per_vb: fee_rate_sat_vb,
            },
            |r| self.client.onchain_send(r),
        )
        .await?;
        Ok(r.txid)
    }

    async fn onchain_bump_fee(
        &self,
        payment_id: &str,
        fee_rate_sat_vb: Option<u64>,
    ) -> BackendResult<String> {
        let r = call(
            SEND_TIMEOUT,
            OnchainBumpFeeRequest {
                payment_id: payment_id.into(),
                fee_rate_sat_per_vb: fee_rate_sat_vb,
            },
            |r| self.client.onchain_bump_fee(r),
        )
        .await?;
        Ok(r.txid)
    }

    async fn sign_message(&self, message: &[u8]) -> BackendResult<String> {
        let r = call(UNARY_TIMEOUT, SignMessageRequest { message: message.to_vec().into() }, |r| {
            self.client.sign_message(r)
        })
        .await?;
        Ok(r.signature)
    }

    async fn verify_signature(
        &self,
        message: &[u8],
        signature: &str,
        pubkey: &str,
    ) -> BackendResult<bool> {
        let r = call(
            UNARY_TIMEOUT,
            VerifySignatureRequest {
                message: message.to_vec().into(),
                signature: signature.into(),
                public_key: pubkey.into(),
            },
            |r| self.client.verify_signature(r),
        )
        .await?;
        Ok(r.valid)
    }

    async fn list_forwards(
        &self,
        page_token: Option<String>,
    ) -> BackendResult<(Vec<Forward>, Option<String>)> {
        let r = call(UNARY_TIMEOUT, ListForwardedPaymentsRequest { page_token }, |r| {
            self.client.list_forwarded_payments(r)
        })
        .await?;
        let items = r
            .forwarded_payments
            .into_iter()
            .map(|f| Forward {
                id: f.id,
                prev_channel_id: f.prev_channel_id,
                next_channel_id: f.next_channel_id,
                inbound_amount_msat: f.inbound_amount_forwarded_msat,
                outbound_amount_msat: f.outbound_amount_forwarded_msat,
                fee_earned_msat: f.total_fee_earned_msat,
                forwarded_at: f.forwarded_at_timestamp,
            })
            .collect();
        Ok((items, r.next_page_token))
    }

    async fn bolt11_receive(
        &self,
        amount_msat: Option<u64>,
        desc: InvoiceDescription,
        expiry_secs: u32,
    ) -> BackendResult<CreatedInvoice> {
        let r = call(
            UNARY_TIMEOUT,
            Bolt11ReceiveRequest { amount_msat, description: Some(description(desc)), expiry_secs },
            |r| self.client.bolt11_receive(r),
        )
        .await?;
        Ok(CreatedInvoice {
            invoice: r.invoice,
            payment_hash: r.payment_hash,
            payment_secret: r.payment_secret,
        })
    }

    async fn bolt11_receive_jit(
        &self,
        amount_msat: u64,
        desc: InvoiceDescription,
        expiry_secs: u32,
    ) -> BackendResult<CreatedInvoice> {
        let r = call(
            // The LSPS2 exchange (connect, get_info, get_invoice) can take a moment.
            SEND_TIMEOUT,
            Bolt11ReceiveViaJitChannelRequest {
                amount_msat,
                description: Some(description(desc)),
                expiry_secs,
            },
            |r| self.client.bolt11_receive_via_jit_channel(r),
        )
        .await?;
        // The RPC returns the invoice only; decode it for the payment hash.
        let d = call(UNARY_TIMEOUT, DecodeInvoiceRequest { invoice: r.invoice.clone() }, |r| {
            self.client.decode_invoice(r)
        })
        .await?;
        Ok(CreatedInvoice {
            invoice: r.invoice,
            payment_hash: d.payment_hash,
            payment_secret: d.payment_secret,
        })
    }

    async fn bolt11_receive_for_hash(
        &self,
        amount_msat: Option<u64>,
        desc: InvoiceDescription,
        expiry_secs: u32,
        payment_hash: &str,
        min_final_cltv_expiry_delta: u16,
    ) -> BackendResult<CreatedInvoice> {
        let r = call(
            UNARY_TIMEOUT,
            Bolt11ReceiveForHashRequest {
                amount_msat,
                description: Some(description(desc)),
                expiry_secs,
                payment_hash: payment_hash.into(),
                min_final_cltv_expiry_delta: Some(min_final_cltv_expiry_delta.into()),
            },
            |r| self.client.bolt11_receive_for_hash(r),
        )
        .await?;
        let d = call(UNARY_TIMEOUT, DecodeInvoiceRequest { invoice: r.invoice.clone() }, |r| {
            self.client.decode_invoice(r)
        })
        .await?;
        // A server that does not know the field ignores it. Such an invoice could be
        // canceled minutes after it is paid, so it must not reach a payer.
        if d.min_final_cltv_expiry_delta < u64::from(min_final_cltv_expiry_delta) {
            return Err(BackendError::Unsupported(
                "hold invoices with a long enough CLTV delta; update ldk-server",
            ));
        }
        Ok(CreatedInvoice {
            invoice: r.invoice,
            payment_hash: d.payment_hash,
            payment_secret: d.payment_secret,
        })
    }

    async fn bolt11_claim_for_id(&self, payment_id: &str, preimage: &str) -> BackendResult<()> {
        call(
            UNARY_TIMEOUT,
            Bolt11ClaimForIdRequest { payment_id: payment_id.into(), preimage: preimage.into() },
            |r| self.client.bolt11_claim_for_id(r),
        )
        .await?;
        Ok(())
    }

    async fn bolt11_fail_for_id(&self, payment_id: &str) -> BackendResult<()> {
        call(UNARY_TIMEOUT, Bolt11FailForIdRequest { payment_id: payment_id.into() }, |r| {
            self.client.bolt11_fail_for_id(r)
        })
        .await?;
        Ok(())
    }

    async fn bolt11_send(
        &self,
        invoice: &str,
        amount_msat: Option<u64>,
        max_fee_msat: Option<u64>,
    ) -> BackendResult<String> {
        let r = call(
            SEND_TIMEOUT,
            Bolt11SendRequest {
                invoice: invoice.into(),
                amount_msat,
                route_parameters: route_params(max_fee_msat),
            },
            |r| self.client.bolt11_send(r),
        )
        .await?;
        Ok(r.payment_id)
    }

    async fn decode_invoice(&self, invoice: &str) -> BackendResult<DecodedInvoice> {
        let r = call(UNARY_TIMEOUT, DecodeInvoiceRequest { invoice: invoice.into() }, |r| {
            self.client.decode_invoice(r)
        })
        .await?;
        Ok(DecodedInvoice {
            payment_hash: r.payment_hash,
            payment_secret: r.payment_secret,
            destination: r.destination,
            amount_msat: r.amount_msat,
            description: r.description,
            description_hash: r.description_hash,
            timestamp: r.timestamp,
            expiry_secs: r.expiry,
            network: r.currency,
            is_expired: r.is_expired,
        })
    }

    async fn bolt12_receive(
        &self,
        desc: &str,
        amount_msat: Option<u64>,
        expiry_secs: Option<u32>,
    ) -> BackendResult<CreatedOffer> {
        let r = call(
            UNARY_TIMEOUT,
            Bolt12ReceiveRequest {
                description: desc.into(),
                amount_msat,
                expiry_secs,
                quantity: None,
            },
            |r| self.client.bolt12_receive(r),
        )
        .await?;
        Ok(CreatedOffer { offer: r.offer, offer_id: r.offer_id })
    }

    async fn decode_offer(&self, offer: &str) -> BackendResult<DecodedOffer> {
        let r = call(UNARY_TIMEOUT, DecodeOfferRequest { offer: offer.into() }, |r| {
            self.client.decode_offer(r)
        })
        .await?;
        let (amount_msat, currency) = match r.amount.and_then(|a| a.amount) {
            Some(t::offer_amount::Amount::BitcoinAmountMsats(m)) => (Some(m), None),
            Some(t::offer_amount::Amount::CurrencyAmount(c)) => (None, Some(format!("{c:?}"))),
            None => (None, None),
        };
        Ok(DecodedOffer {
            offer_id: r.offer_id,
            description: r.description,
            issuer: r.issuer,
            amount_msat,
            currency,
            absolute_expiry: r.absolute_expiry,
            chains: r.chains,
            is_expired: r.is_expired,
            paths: r.paths.len(),
            intro_nodes: r
                .paths
                .iter()
                .filter_map(|p| match &p.introduction_node {
                    Some(t::blinded_path::IntroductionNode::NodeId(id)) => Some(id.clone()),
                    _ => None,
                })
                .collect(),
        })
    }

    async fn bolt12_send(
        &self,
        offer: &str,
        amount_msat: Option<u64>,
        payer_note: Option<String>,
        max_fee_msat: Option<u64>,
    ) -> BackendResult<String> {
        let r = call(
            SEND_TIMEOUT,
            Bolt12SendRequest {
                offer: offer.into(),
                amount_msat,
                quantity: None,
                payer_note,
                route_parameters: route_params(max_fee_msat),
            },
            |r| self.client.bolt12_send(r),
        )
        .await?;
        Ok(r.payment_id)
    }

    async fn bolt12_payer_proof(
        &self,
        payment_id: &str,
        preimage: &str,
        invoice: &str,
        disclose_note: bool,
    ) -> BackendResult<String> {
        let r = call(
            UNARY_TIMEOUT,
            Bolt12CreatePayerProofRequest {
                payment_id: payment_id.into(),
                payment_preimage: preimage.into(),
                invoice: invoice.into(),
                options: disclose_note.then(|| t::PayerProofOptions {
                    include_invoice_amount: true,
                    extra_tlv_types: vec![INVREQ_PAYER_NOTE_TLV],
                    ..Default::default()
                }),
            },
            |r| self.client.bolt12_create_payer_proof(r),
        )
        .await?;
        Ok(r.payer_proof)
    }

    async fn payment(&self, id: &str) -> BackendResult<Option<LnPayment>> {
        match call(UNARY_TIMEOUT, GetPaymentDetailsRequest { payment_id: id.into() }, |r| {
            self.client.get_payment_details(r)
        })
        .await
        {
            Ok(r) => Ok(r.payment.and_then(convert_payment)),
            Err(BackendError::InvalidRequest(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn list_payments(
        &self,
        page_token: Option<String>,
    ) -> BackendResult<(Vec<LnPayment>, Option<String>)> {
        let r = call(UNARY_TIMEOUT, ListPaymentsRequest { page_token }, |r| {
            self.client.list_payments(r)
        })
        .await?;
        Ok((r.payments.into_iter().filter_map(convert_payment).collect(), r.next_page_token))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// Calls a server that fails with `error` the first `failures` times. Returns the result
    /// and how many requests the server saw.
    async fn call_failing(
        failures: u32,
        code: LdkServerErrorCode,
        message: &str,
    ) -> (BackendResult<&'static str>, u32) {
        let seen = AtomicU32::new(0);
        let r = call(UNARY_TIMEOUT, "request", |r| {
            let failed = seen.fetch_add(1, Ordering::Relaxed) < failures;
            let e = LdkServerError::new(code.clone(), message);
            async move {
                if failed {
                    Err(e)
                } else {
                    Ok(r)
                }
            }
        })
        .await;
        (r, seen.into_inner())
    }

    #[tokio::test]
    async fn retries_while_ldk_server_is_busy() {
        let (r, seen) = call_failing(3, LdkServerErrorCode::InternalError, BUSY_MESSAGE).await;
        assert_eq!(r.unwrap(), "request");
        assert_eq!(seen, 4);
    }

    #[tokio::test]
    async fn gives_up_when_ldk_server_stays_busy() {
        let (r, seen) =
            call_failing(u32::MAX, LdkServerErrorCode::InternalError, BUSY_MESSAGE).await;
        assert!(matches!(r, Err(BackendError::Unavailable(_))));
        assert_eq!(seen, BUSY_ATTEMPTS);
    }

    /// The request may have been carried out: sending a payment again could pay twice.
    #[tokio::test]
    async fn never_retries_other_failures() {
        use LdkServerErrorCode::*;
        for (code, message) in [
            (InternalError, "gRPC request failed: connection reset"),
            (InternalError, "gRPC stream became unavailable: server shutting down"),
            (InternalServerError, BUSY_MESSAGE),
            (LightningError, "no route"),
        ] {
            let (r, seen) = call_failing(1, code, message).await;
            assert!(r.is_err(), "{message}");
            assert_eq!(seen, 1, "{message}");
        }
    }

    #[test]
    fn busy_backoff_grows_to_its_maximum() {
        for retry in 0..40 {
            let full = BUSY_BACKOFF_MIN * 2u32.pow(retry.min(16));
            let full = full.min(BUSY_BACKOFF_MAX);
            let wait = busy_backoff(retry);
            assert!(wait >= full / 2 && wait <= full, "retry {retry}: {wait:?}");
        }
    }
}
