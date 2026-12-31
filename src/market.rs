//! Source adapters and bounded public-market state. No private exchange API.
use futures_util::{SinkExt, StreamExt};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{str::FromStr, sync::{Arc, Mutex}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub const SYMBOLS: &[&str] = &["BTCUSDT", "ETHUSDT", "SOLUSDT", "BNBUSDT", "XRPUSDT"];
pub fn valid_symbol(symbol:&str)->bool {
    (5..=24).contains(&symbol.len()) && symbol.ends_with("USDT") && symbol.bytes().all(|b|b.is_ascii_uppercase()||b.is_ascii_digit())
}
pub const INTERVALS: &[&str] = &["1m", "5m", "15m", "1h", "4h", "1d"];
pub const MAX_CANDLES: usize = 1000;
pub const FRESHNESS: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source { Demo, Binance }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub source: Source,
    pub symbol: String,
    pub interval: String,
}
impl Default for Selection {
    fn default() -> Self {
        Self { source: Source::Binance, symbol: "BTCUSDT".into(), interval: "5m".into() }
    }
}
impl Selection {
    pub fn valid(&self) -> bool {
        (match self.source { Source::Demo=>SYMBOLS.contains(&self.symbol.as_str()),Source::Binance=>valid_symbol(&self.symbol) }) && INTERVALS.contains(&self.interval.as_str())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Candle {
    pub time: u64, // open time in UTC milliseconds
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub closed: bool,
}
impl Candle {
    fn valid(&self) -> bool {
        [self.open, self.high, self.low, self.close].iter().all(|x| x.is_finite() && *x > 0.0)
            && self.volume.is_finite() && self.volume >= 0.0
            && self.high >= self.open.max(self.close) && self.low <= self.open.min(self.close)
            && self.high >= self.low
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Level { pub price: Decimal, pub quantity: Decimal }
#[derive(Debug, Clone, Default, Serialize)]
pub struct Book { pub bids: Vec<Level>, pub asks: Vec<Level> }
impl Book {
    pub fn valid(&self) -> bool {
        !self.bids.is_empty() && !self.asks.is_empty()
            && self.bids.iter().chain(&self.asks).all(|l| l.price > Decimal::ZERO && l.price <= Decimal::from(1_000_000_000_i64) && l.quantity > Decimal::ZERO && l.quantity <= Decimal::from(1_000_000_000_i64))
            && self.bids.windows(2).all(|w| w[0].price > w[1].price)
            && self.asks.windows(2).all(|w| w[0].price < w[1].price)
            && self.bids[0].price < self.asks[0].price
    }
    pub fn mid(&self) -> Option<Decimal> {
        if !self.valid() { return None; }
        Some((self.bids[0].price + self.asks[0].price) / Decimal::new(2, 0))
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Trade { pub time: u64, pub price: Decimal, pub quantity: Decimal, pub sell: bool }
#[derive(Debug, Clone, Serialize)]
pub struct Market {
    pub selection: Selection,
    pub generation: u64,
    pub candles: Vec<Candle>,
    pub history_revision: u64,
    pub book: Book,
    pub trades: Vec<Trade>,
    pub status: &'static str,
    pub detail: String,
    pub local_us: u64,
    pub last_update_ms: Option<u64>,
    #[serde(skip)]
    pub last_book: Option<Instant>,
    #[serde(skip)]
    pub last_book_id: Option<u64>,
}
impl Market {
    pub fn new(selection: Selection, generation: u64) -> Self {
        Self { selection, generation, history_revision: 0, candles: vec![], book: Book::default(), trades: vec![],
            status: "connecting", detail: "Starting market feed".into(), local_us: 0,
            last_update_ms: None, last_book: None, last_book_id: None }
    }
    pub fn fresh(&self) -> bool {
        self.status == "ready" && self.last_book.is_some_and(|t| t.elapsed() <= FRESHNESS) && self.book.valid()
    }
    fn disconnect(&mut self, detail: String) {
        self.status = "reconnecting";
        self.detail = detail;
        self.book = Book::default();
        self.last_book = None;
        self.last_book_id = None;
    }
    // The UI may reuse all bars except the current one while this revision matches.
    // New buckets, REST reloads and corrections to previous bars invalidate the prefix.
    fn load_history(&mut self, candles: Vec<Candle>) {
        self.candles = candles;
        self.history_revision += 1;
    }
    fn insert_candle(&mut self, c: Candle) {
        if !c.valid() { return; }
        if self.candles.last().map(|x| x.time) != Some(c.time) {
            self.history_revision += 1;
        }
        match self.candles.binary_search_by_key(&c.time, |x| x.time) {
            Ok(i) => {
                // Ignore late updates that would reopen a final candle.
                if !self.candles[i].closed || c.closed { self.candles[i] = c; }
            }
            Err(i) => self.candles.insert(i, c),
        }
        if self.candles.len() > MAX_CANDLES { self.candles.drain(..self.candles.len()-MAX_CANDLES); }
    }
    fn invalidate_book(&mut self) {
        self.book = Book::default();
        self.last_book = None;
        self.status = "waiting";
        self.detail = "Invalid depth snapshot; execution paused".into();
    }
    fn replace_book(&mut self, b: Book, id: u64) {
        if self.last_book_id.is_some_and(|old| id <= old) { return; }
        if !b.valid() { self.last_book_id = Some(id); self.invalidate_book(); return; }
        self.book = b;
        self.last_book_id = Some(id);
        self.last_book = Some(Instant::now());
        self.status = "ready";
        self.detail = match self.selection.source { Source::Demo => "Synthetic market", Source::Binance => "Public Binance spot data" }.into();
    }
    fn push_trade(&mut self, trade: Trade) {
        if trade.price <= Decimal::ZERO || trade.quantity <= Decimal::ZERO { return; }
        self.trades.insert(0, trade);
        self.trades.truncate(30);
    }
}
pub type Shared = Arc<Mutex<crate::Engine>>;
fn update(shared: &Shared, generation: u64, f: impl FnOnce(&mut Market)) {
    let mut e = shared.lock().expect("engine lock");
    if e.market.generation != generation { return; }
    f(&mut e.market);
    if e.market.fresh() {
        let mark = e.market.book.mid().expect("validated book");
        let source = e.market.selection.source;
        let symbol = e.market.selection.symbol.clone();
        e.account_mut(source).mark(&symbol, mark);
    }
}
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}
pub fn interval_ms(interval: &str) -> u64 {
    match interval { "1m" => 60_000, "5m" => 300_000, "15m" => 900_000, "1h" => 3_600_000, "4h" => 14_400_000, "1d" => 86_400_000, _ => 60_000 }
}
fn base_price(s: &str) -> f64 {
    match s { "ETHUSDT" => 3150.0, "SOLUSDT" => 145.0, "BNBUSDT" => 610.0, "XRPUSDT" => 1.25, _ => 96_500.0 }
}
fn dec(value: f64) -> Decimal {
    Decimal::from_str(&format!("{value:.8}")).expect("finite demo value")
}
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 32) as f64) / (u32::MAX as f64)
    }
}
fn demo_book(price: f64) -> Book {
    let step = price * 0.00008;
    let bids = (1..=20).map(|i| Level { price: dec(price-step*i as f64), quantity: dec((1.0+i as f64*0.73)*18000.0/price) }).collect();
    let asks = (1..=20).map(|i| Level { price: dec(price+step*i as f64), quantity: dec((1.8+i as f64*0.56)*18000.0/price) }).collect();
    Book { bids, asks }
}

async fn demo(shared: Shared, sel: Selection, generation: u64) {
    let dt = interval_ms(&sel.interval);
    let base = base_price(&sel.symbol);
    let end = now_ms()/dt*dt;
    let mut rng = Rng(885113);
    let mut price = base*0.975;
    let mut candles = Vec::with_capacity(MAX_CANDLES);
    for i in 0..MAX_CANDLES {
        let open = price;
        price *= 1.0 + (rng.next()-0.48)*0.004;
        let range = price*0.003*rng.next();
        candles.push(Candle { time: end.saturating_sub((MAX_CANDLES-1-i) as u64*dt), open, close:price,
            high:open.max(price)+range, low:open.min(price)-range, volume: 2.0+rng.next()*40.0,
            closed:i+1<MAX_CANDLES });
    }
    update(&shared, generation, |m| { m.load_history(candles); });
    let mut id = 0;
    loop {
        let start = Instant::now();
        let time = now_ms();
        let bucket = time/dt*dt;
        let old = price;
        price *= 1.0+(rng.next()-0.5)*0.00045;
        let volume = 0.01+rng.next()*0.3;
        id += 1;
        let book = demo_book(price);
        update(&shared, generation, |m| {
            if let Some(last) = m.candles.last_mut() {
                if last.time == bucket {
                    last.close = price;
                    last.high = last.high.max(price);
                    last.low = last.low.min(price);
                    last.volume += volume;
                } else {
                    last.closed = true;
                    m.insert_candle(Candle { time:bucket, open:old, close:price, high:old.max(price), low:old.min(price), volume, closed:false });
                }
            }
            m.replace_book(book, id);
            m.push_trade(Trade { time, price:dec(price), quantity:dec(volume), sell:price<old });
            m.last_update_ms = Some(time);
            m.local_us = start.elapsed().as_micros() as u64;
        });
        sleep(Duration::from_millis(250)).await;
    }
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|x| x.is_finite())
}
fn decimal(v: &Value) -> Option<Decimal> { Decimal::from_str(v.as_str()?).ok() }
fn levels(v: &Value) -> Option<Vec<Level>> {
    v.as_array()?.iter().take(20).map(|row| Some(Level { price:decimal(row.get(0)?)?, quantity:decimal(row.get(1)?)? })).collect()
}
fn rest_candle(v: &Value, now: u64) -> Option<Candle> {
    let c = Candle { time:v.get(0)?.as_u64()?, open:number(v.get(1)?)?, high:number(v.get(2)?)?,
        low:number(v.get(3)?)?, close:number(v.get(4)?)?, volume:number(v.get(5)?)?, closed:v.get(6)?.as_u64()? < now };
    c.valid().then_some(c)
}
fn stream_candle(v: &Value) -> Option<Candle> {
    let c = Candle { time:v["t"].as_u64()?, open:number(&v["o"])?, high:number(&v["h"])?, low:number(&v["l"])?,
        close:number(&v["c"])?, volume:number(&v["v"])?, closed:v["x"].as_bool()? };
    c.valid().then_some(c)
}
fn apply_message(m: &mut Market, stream: &str, data: &Value) {
    let Some((symbol, channel)) = stream.split_once('@') else { return };
    if !symbol.eq_ignore_ascii_case(&m.selection.symbol) { return; }
    if channel == "depth20@100ms" {
        if let (Some(bids), Some(asks), Some(id)) = (levels(&data["bids"]), levels(&data["asks"]), data["lastUpdateId"].as_u64()) {
            m.replace_book(Book { bids, asks }, id);
        } else { m.invalidate_book(); }
    } else if channel == "trade" {
        if let (Some(price), Some(quantity), Some(time), Some(sell)) = (decimal(&data["p"]),decimal(&data["q"]),data["T"].as_u64(),data["m"].as_bool()) {
            m.push_trade(Trade { price, quantity, time, sell });
        }
    } else if channel.strip_prefix("kline_") == Some(m.selection.interval.as_str()) {
        if let Some(c) = stream_candle(&data["k"]) { m.insert_candle(c); }
    }
}
async fn binance_session(shared: &Shared, sel: &Selection, generation: u64, client: &reqwest::Client) -> Result<(), String> {
    let response = client.get("https://data-api.binance.vision/api/v3/klines")
        .query(&[("symbol", sel.symbol.as_str()), ("interval",sel.interval.as_str()), ("limit","1000")])
        .send().await.map_err(|e| format!("History: {e}"))?;
    // Respect exchange throttling instead of hammering the endpoint.
    if response.status().as_u16() == 429 || response.status().as_u16() == 418 {
        let seconds = response.headers().get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(120).max(60);
        update(shared, generation, |m| m.disconnect(format!("Exchange rate limited requests; retrying after {seconds}s")));
        sleep(Duration::from_secs(seconds)).await;
        return Err("Exchange rate limit cooldown completed".into());
    }
    let history = response.error_for_status().map_err(|e| format!("History: {e}"))?
        .json::<Vec<Value>>().await.map_err(|e| format!("History response: {e}"))?;
    let now = now_ms();
    let mut candles: Vec<Candle> = history.iter().filter_map(|v| rest_candle(v, now)).collect();
    if candles.is_empty() { return Err("No valid historical candles".into()); }
    // Conservatively exclude the most recent REST bar from research until WS confirms closure.
    if let Some(last) = candles.last_mut() { last.closed = false; }
    update(shared, generation, |m| { m.load_history(candles); m.trades.clear(); });
    let symbol = sel.symbol.to_ascii_lowercase();
    let url = format!("wss://data-stream.binance.vision/stream?streams={symbol}@depth20@100ms/{symbol}@trade/{symbol}@kline_{}",sel.interval);
    let (mut socket, _) = timeout(Duration::from_secs(15),connect_async(url))
        .await.map_err(|_| "WebSocket connection timeout".to_string())?
        .map_err(|e| format!("WebSocket: {e}"))?;
    loop {
        let frame = timeout(Duration::from_secs(15),socket.next()).await.map_err(|_| "WebSocket idle timeout".to_string())?
            .ok_or("WebSocket closed")?.map_err(|e| format!("WebSocket: {e}"))?;
        let start = Instant::now();
        match frame {
            Message::Ping(payload) => socket.send(Message::Pong(payload)).await.map_err(|e| format!("Pong: {e}"))?,
            Message::Close(_) => return Err("Exchange closed the connection".into()),
            Message::Text(text) => {
                let Ok(v) = serde_json::from_str::<Value>(text.as_str()) else { continue };
                let Some(stream) = v["stream"].as_str() else { continue };
                update(shared, generation, |m| {
                    apply_message(m, stream, &v["data"]);
                    m.last_update_ms = Some(now_ms());
                    m.local_us = start.elapsed().as_micros() as u64;
                });
            }
            _ => {}
        }
    }
}
async fn binance(shared: Shared, sel: Selection, generation: u64) {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(12)).build().expect("HTTP client");
    let mut delay = 2;
    loop {
        let began = Instant::now();
        let error = binance_session(&shared, &sel, generation, &client).await.err().unwrap_or_else(||"Feed ended".into());
        update(&shared, generation, |m| m.disconnect(error));
        if began.elapsed() > Duration::from_secs(60) { delay = 2; }
        sleep(Duration::from_secs(delay)).await;
        delay = (delay*2).min(60);
    }
}
pub async fn run(shared: Shared, mut config: tokio::sync::watch::Receiver<(Selection,u64)>) {
    loop {
        let (selection,generation) = config.borrow_and_update().clone();
        let worker = async {
            match selection.source {
                Source::Demo => demo(shared.clone(),selection,generation).await,
                Source::Binance => binance(shared.clone(),selection,generation).await,
            }
        };
        tokio::select! { _ = worker => {}, changed = config.changed() => { if changed.is_err() { break; } } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test] fn default_public_feed_waits_for_market_data_without_synthetic_fallback() {
        let selection=Selection::default();
        assert_eq!(selection.source,Source::Binance);
        let mut m=Market::new(selection,1);
        assert!(m.candles.is_empty());
        assert!(m.trades.is_empty());
        assert!(!m.fresh());
        m.disconnect("offline".into());
        assert_eq!(m.selection.source,Source::Binance);
        assert_eq!(m.status,"reconnecting");
        assert!(m.candles.is_empty());
        assert!(m.book.bids.is_empty() && m.book.asks.is_empty());
        assert!(!m.fresh());
    }
    #[test] fn invalid_book_and_out_of_order_snapshot_are_ignored() {
        let mut m = Market::new(Selection::default(),1);
        m.replace_book(demo_book(100.0),5);
        let before=m.book.bids[0].price;
        m.replace_book(demo_book(200.0),4);
        assert_eq!(m.book.bids[0].price,before);
        m.replace_book(Book::default(),6);
        assert_eq!(m.last_book_id,Some(6));
        assert!(!m.fresh());
        m.replace_book(demo_book(100.0),7);
        assert!(m.fresh());
        m.disconnect("offline".into());
        assert!(!m.fresh());
    }
    #[test] fn stale_book_blocks_execution() {
        let mut m=Market::new(Selection::default(),1);
        m.replace_book(demo_book(100.0),1);
        m.last_book=Some(Instant::now()-Duration::from_secs(4));
        assert!(!m.fresh());
    }
    #[test]
    #[ignore = "opt-in local latency benchmark; run in release mode"]
    fn benchmark_partial_depth() {
        let mut m=Market::new(Selection::default(),1);
        let mut timings=Vec::with_capacity(100_000);
        for id in 1..=100_000 {
            let packet=format!(r#"{{"lastUpdateId":{id},"bids":[["99","2"]],"asks":[["101","3"]]}}"#);
            let start=Instant::now();
            let v:Value=serde_json::from_str(&packet).unwrap();
            apply_message(&mut m,"btcusdt@depth20@100ms",&v);
            timings.push(start.elapsed().as_nanos());
        }
        timings.sort_unstable();
        println!("Synthetic one-level parse + replace: p50={} ns, p95={} ns, p99={} ns", timings[49_999], timings[94_999], timings[98_999]);
        assert_eq!(m.last_book_id,Some(100_000));
    }
    #[test] fn valid_partial_depth_and_kline() {
        let mut m=Market::new(Selection::default(),1);
        apply_message(&mut m,"btcusdt@depth20@100ms",&json!({"lastUpdateId":2,"bids":[["99","2"]],"asks":[["101","3"]]}));
        assert!(m.fresh());
        apply_message(&mut m,"btcusdt@kline_5m",&json!({"k":{"t":100,"o":"99","h":"102","l":"98","c":"101","v":"12.1","x":true}}));
        assert_eq!(m.candles.len(),1);
        assert!(m.candles[0].closed);
    }
}

#[cfg(test)]
mod revision_tests {
    use super::*;
    #[test]
    fn corrections_rollovers_and_reseeds_invalidate_cached_bars() {
        let mut m = Market::new(Selection::default(), 1);
        let bar = Candle {time:1,open:1.,close:1.,low:1.,high:2.,volume:1.,closed:false};
        m.load_history(vec![bar]);
        m.insert_candle(Candle{close:2., ..bar});
        assert_eq!(m.history_revision, 1);
        m.insert_candle(Candle{time:2, ..bar});
        m.insert_candle(Candle{closed:true, ..bar});
        assert_eq!(m.history_revision, 3);
        m.load_history(vec![bar]);
        assert_eq!(m.history_revision, 4);
    }
}
