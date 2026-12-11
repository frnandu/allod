//! Fiat exchange rates (SPEC §13.2). Allod fetches rates server-side, so the browser never
//! contacts a rate service. Every source is asked and the price is the average of those
//! that quote the currency, so one source that is down or off does not decide the value
//! shown. Results (and failures) are cached for a minute.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

const CACHE_TTL: Duration = Duration::from_secs(60);

/// Where rates come from. All of them are asked; none is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RateSource {
    /// yadio.io: about 145 currencies.
    Yadio,
    /// CoinGecko: about 45 fiat currencies.
    Coingecko,
    /// blockchain.info ticker: about 30 currencies.
    Blockchain,
}

impl RateSource {
    pub const ALL: [RateSource; 3] =
        [RateSource::Yadio, RateSource::Coingecko, RateSource::Blockchain];

    pub fn as_str(self) -> &'static str {
        match self {
            RateSource::Yadio => "yadio",
            RateSource::Coingecko => "coingecko",
            RateSource::Blockchain => "blockchain",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == s)
    }

    /// Name shown to the owner ("average of Yadio, CoinGecko and blockchain.info").
    pub fn name(self) -> &'static str {
        match self {
            RateSource::Yadio => "Yadio",
            RateSource::Coingecko => "CoinGecko",
            RateSource::Blockchain => "blockchain.info",
        }
    }

    /// Host the node contacts (it sees the node's IP address).
    pub fn host(self) -> &'static str {
        match self {
            RateSource::Yadio => "api.yadio.io",
            RateSource::Coingecko => "api.coingecko.com",
            RateSource::Blockchain => "blockchain.info",
        }
    }
}

/// BTC price per currency (ISO 4217, uppercase).
pub type Rates = BTreeMap<String, f64>;

#[derive(Debug, thiserror::Error)]
pub enum FiatError {
    #[error("rate source {0} unavailable: {1}")]
    Unavailable(&'static str, String),
    #[error("no exchange rate source answers")]
    NoSource,
    #[error("no exchange rate source offers {0}")]
    UnknownCurrency(String),
}

/// The price of one bitcoin in a currency: the average of the sources that quote it.
#[derive(Debug, Clone, PartialEq)]
pub struct Quote {
    pub price: f64,
    /// Each source's own price, in [`RateSource::ALL`] order.
    pub sources: Vec<(RateSource, f64)>,
}

/// Codes some sources list that are not fiat money.
const NOT_FIAT: &[&str] = &[
    "BTC", "ETH", "LTC", "BCH", "BNB", "EOS", "XRP", "XLM", "LINK", "DOT", "YFI", "SOL", "BITS",
    "SATS", "XDR", "XAG", "XAU", "USDT", "USDC",
];

fn is_fiat_code(code: &str) -> bool {
    code.len() == 3 && code.chars().all(|c| c.is_ascii_uppercase()) && !NOT_FIAT.contains(&code)
}

/// Parses yadio `GET /exrates/BTC`: `{"BTC": {"USD": 81573.3, ...}}`.
pub fn parse_yadio(v: &serde_json::Value) -> Rates {
    numbers(v.get("BTC"))
}

/// Parses blockchain.info `GET /ticker`: `{"USD": {"15m": .., "last": 81548, ...}, ...}`.
pub fn parse_blockchain(v: &serde_json::Value) -> Rates {
    let last = v.as_object().map(|obj| {
        obj.iter().filter_map(|(k, q)| Some((k.clone(), q.get("last")?.clone()))).collect()
    });
    numbers(last.map(serde_json::Value::Object).as_ref())
}

/// Parses CoinGecko `simple/price?ids=bitcoin&vs_currencies=..`: `{"bitcoin": {"eur": ..}}`.
pub fn parse_coingecko(v: &serde_json::Value) -> Rates {
    numbers(v.get("bitcoin"))
}

fn numbers(v: Option<&serde_json::Value>) -> Rates {
    let mut out = Rates::new();
    if let Some(obj) = v.and_then(|v| v.as_object()) {
        for (k, val) in obj {
            let code = k.to_ascii_uppercase();
            if let Some(n) = val.as_f64() {
                if is_fiat_code(&code) && n.is_finite() && n > 0.0 {
                    out.insert(code, n);
                }
            }
        }
    }
    out
}

/// Fetches and caches rates.
pub struct FiatService {
    http: reqwest::Client,
    /// Per source: when it was asked, and its rates (`None`: it did not answer).
    cache: Mutex<HashMap<RateSource, (Instant, Option<Rates>)>>,
    /// The sources asked; tests narrow it to the ones they preload.
    sources: std::sync::Mutex<Vec<RateSource>>,
    preloaded: std::sync::atomic::AtomicBool,
}

impl Default for FiatService {
    fn default() -> Self {
        Self::new()
    }
}

impl FiatService {
    pub fn new() -> Self {
        FiatService {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .user_agent(concat!("allod/", env!("CARGO_PKG_VERSION")))
                .build()
                .expect("http client"),
            cache: Mutex::new(HashMap::new()),
            sources: std::sync::Mutex::new(RateSource::ALL.to_vec()),
            preloaded: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn sources(&self) -> Vec<RateSource> {
        self.sources.lock().expect("fiat sources").clone()
    }

    async fn get(&self, source: RateSource, url: &str) -> Result<serde_json::Value, FiatError> {
        let err = |e: reqwest::Error| FiatError::Unavailable(source.host(), e.to_string());
        let response =
            self.http.get(url).send().await.map_err(err)?.error_for_status().map_err(err)?;
        allod_lnurl::bounded_response_json(response, allod_lnurl::JSON_RESPONSE_LIMIT)
            .await
            .map_err(|e| FiatError::Unavailable(source.host(), e.to_string()))
    }

    async fn fetch(&self, source: RateSource) -> Result<Rates, FiatError> {
        let rates = match source {
            RateSource::Yadio => {
                parse_yadio(&self.get(source, "https://api.yadio.io/exrates/BTC").await?)
            }
            RateSource::Blockchain => {
                parse_blockchain(&self.get(source, "https://blockchain.info/ticker").await?)
            }
            RateSource::Coingecko => {
                let list = self
                    .get(source, "https://api.coingecko.com/api/v3/simple/supported_vs_currencies")
                    .await?;
                let codes: Vec<String> = list
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|c| c.as_str())
                            .filter(|c| is_fiat_code(&c.to_ascii_uppercase()))
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let url = format!(
                    "https://api.coingecko.com/api/v3/simple/price?ids=bitcoin&vs_currencies={}",
                    codes.join(",")
                );
                parse_coingecko(&self.get(source, &url).await?)
            }
        };
        if rates.is_empty() {
            return Err(FiatError::Unavailable(source.host(), "no rates in response".into()));
        }
        Ok(rates)
    }

    /// All rates from `source`, cached for a minute (a failure too, so a source that is
    /// down does not slow every request).
    async fn rates(&self, source: RateSource) -> Option<Rates> {
        if let Some((at, rates)) = self.cache.lock().await.get(&source) {
            if at.elapsed() < CACHE_TTL {
                return rates.clone();
            }
        }
        let rates = match self.fetch(source).await {
            Ok(r) => Some(r),
            Err(e) => {
                tracing::warn!(source = source.as_str(), "exchange rates unavailable: {e}");
                None
            }
        };
        self.cache.lock().await.insert(source, (Instant::now(), rates.clone()));
        rates
    }

    /// Every source's rates, asked at once; sources that did not answer are left out.
    async fn all_rates(&self) -> Vec<(RateSource, Rates)> {
        let sources = self.sources();
        let answers = futures_util::future::join_all(sources.iter().map(|s| self.rates(*s))).await;
        sources.into_iter().zip(answers).filter_map(|(s, r)| Some((s, r?))).collect()
    }

    /// Currencies at least one source offers, sorted.
    pub async fn currencies(&self) -> Result<Vec<String>, FiatError> {
        let all = self.all_rates().await;
        if all.is_empty() {
            return Err(FiatError::NoSource);
        }
        let codes: BTreeSet<String> = all.into_iter().flat_map(|(_, r)| r.into_keys()).collect();
        Ok(codes.into_iter().collect())
    }

    /// The price of one bitcoin in `currency`: the average of the sources that quote it.
    pub async fn quote(&self, currency: &str) -> Result<Quote, FiatError> {
        let all = self.all_rates().await;
        if all.is_empty() {
            return Err(FiatError::NoSource);
        }
        let sources: Vec<(RateSource, f64)> =
            all.into_iter().filter_map(|(s, r)| Some((s, *r.get(currency)?))).collect();
        if sources.is_empty() {
            return Err(FiatError::UnknownCurrency(currency.to_string()));
        }
        let price = sources.iter().map(|(_, p)| p).sum::<f64>() / sources.len() as f64;
        Ok(Quote { price, sources })
    }

    /// BTC price in `currency` (the average of the sources).
    pub async fn price(&self, currency: &str) -> Result<f64, FiatError> {
        Ok(self.quote(currency).await?.price)
    }

    /// Test helper: preloads `source`'s rates. From then on only preloaded sources are
    /// asked, so tests never reach the network.
    pub async fn preload(&self, source: RateSource, rates: Rates) {
        self.cache.lock().await.insert(source, (Instant::now(), Some(rates)));
        let mut sources = self.sources.lock().expect("fiat sources");
        if !self.preloaded.swap(true, std::sync::atomic::Ordering::Relaxed) {
            sources.clear();
        }
        if !sources.contains(&source) {
            sources.push(source);
            sources.sort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_each_source_and_drops_non_fiat() {
        let y = parse_yadio(
            &json!({"BTC": {"BTC": 1, "USD": 81573.34, "ARS": 134492392.27, "bad": "x"}}),
        );
        assert_eq!(y.keys().collect::<Vec<_>>(), ["ARS", "USD"]);
        let b = parse_blockchain(&json!({
            "USD": {"15m": 81500, "last": 81548, "buy": 81548, "sell": 81548, "symbol": "USD"},
            "EUR": {"15m": 73300, "last": 73301, "symbol": "EUR"},
            "XAU": {"last": 30.1},
            "ARS": {"symbol": "ARS"}
        }));
        assert_eq!(b.get("EUR"), Some(&73301.0));
        assert_eq!(b.keys().collect::<Vec<_>>(), ["EUR", "USD"]);
        let c = parse_coingecko(&json!({"bitcoin": {"eur": 73237, "xau": 30.1, "sats": 1e8}}));
        assert_eq!(c.keys().collect::<Vec<_>>(), ["EUR"]);
        assert!(parse_yadio(&json!({})).is_empty());
        assert!(parse_blockchain(&json!([])).is_empty());
    }

    #[test]
    fn source_names_round_trip() {
        for s in RateSource::ALL {
            assert_eq!(RateSource::parse(s.as_str()), Some(s));
        }
        assert!(RateSource::parse("mempool").is_none());
    }

    #[tokio::test]
    async fn price_is_the_average_of_the_sources_that_quote_it() {
        let f = FiatService::new();
        f.preload(RateSource::Yadio, [("EUR".into(), 70_000.0), ("ARS".into(), 1e8)].into()).await;
        f.preload(RateSource::Blockchain, [("EUR".into(), 72_000.0)].into()).await;
        let q = f.quote("EUR").await.unwrap();
        assert_eq!(q.price, 71_000.0);
        assert_eq!(q.sources, [(RateSource::Yadio, 70_000.0), (RateSource::Blockchain, 72_000.0)]);
        // Only Yadio has ARS: its price alone.
        assert_eq!(f.price("ARS").await.unwrap(), 1e8);
        assert!(matches!(f.price("NGN").await, Err(FiatError::UnknownCurrency(_))));
        // The list is every source's currencies together.
        assert_eq!(f.currencies().await.unwrap(), ["ARS", "EUR"]);
    }

    #[tokio::test]
    async fn a_source_that_does_not_answer_is_left_out() {
        let f = FiatService::new();
        f.preload(RateSource::Yadio, [("USD".into(), 100_000.0)].into()).await;
        f.cache.lock().await.insert(RateSource::Coingecko, (Instant::now(), None));
        f.sources.lock().unwrap().push(RateSource::Coingecko);
        let q = f.quote("USD").await.unwrap();
        assert_eq!(q.sources, [(RateSource::Yadio, 100_000.0)]);
        assert_eq!(q.price, 100_000.0);
    }
}
