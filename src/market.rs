//! Source adapters and bounded public-market state. No private exchange API.
use futures_util::{SinkExt, StreamExt};
use crate::depth::{DepthBook, DepthUpdate, SNAPSHOT_LIMIT};
use crate::instrument::InstrumentRules;
use crate::history::{self,HistoryCache};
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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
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
    pub(crate) fn valid(&self) -> bool {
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
    pub instrument: Option<InstrumentRules>,
    #[serde(skip)]
    pub archive: Arc<Vec<Candle>>,
    pub research_bars: usize,
    pub history_total:usize,
    pub research_start:Option<u64>,
    pub history_oldest:Option<u64>,
    pub history_latest:Option<u64>,
    #[serde(skip)]
    pub archive_start:usize,
    #[serde(skip)]
    pub history_seed:u64,
    #[serde(skip)]
    pub auto_repaired_seed:u64,
    #[serde(skip)]
    pub history_job_id:u64,
    pub history_job:crate::backfill::Progress,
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
    #[serde(skip)]
    pub last_book_ms: Option<u64>,
}
impl Market {
    pub fn new(selection: Selection, generation: u64) -> Self {
        let instrument=(selection.source==Source::Demo).then(InstrumentRules::demo);
        Self { selection, generation, instrument, archive:Arc::new(vec![]), research_bars:0, history_total:0,research_start:None,history_oldest:None,history_latest:None,
            archive_start:0,history_seed:0,auto_repaired_seed:0,history_job_id:0,history_job:Default::default(),history_revision: 0, candles: vec![], book: Book::default(), trades: vec![],
            status: "connecting", detail: "Starting market feed".into(), local_us: 0,
            last_update_ms: None, last_book: None, last_book_id: None, last_book_ms:None }
    }
    pub fn research_history(&self)->&[Candle] {
        match self.selection.source {Source::Demo=>&self.candles,Source::Binance=>&self.archive[self.archive_start..]}
    }
    pub(crate) fn install_archive(&mut self,bars:Arc<Vec<Candle>>,start:usize){
        self.archive=bars;self.archive_start=start;
        self.refresh_archive_summary();
    }
    fn refresh_archive_summary(&mut self){
        self.history_total=self.archive.len();
        self.research_bars=self.archive.len().saturating_sub(self.archive_start);
        self.research_start=self.archive.get(self.archive_start).map(|b|b.time);
        self.history_oldest=self.archive.first().map(|b|b.time);
        self.history_latest=self.archive.last().map(|b|b.time);
    }
    fn archive_candle(&mut self,c:Candle)->bool{
        if !c.closed || !c.valid() || self.archive.last()==Some(&c){return false;}
        let dt=interval_ms(&self.selection.interval);
        if c.time%dt!=0 {return false;}
        match self.archive.binary_search_by_key(&c.time,|bar|bar.time) {
            Ok(i) => {
                if self.archive[i]==c {return false;}
                Arc::make_mut(&mut self.archive)[i]=c;
            }
            Err(i) if i==self.archive.len() => {
                if self.archive.last().is_some_and(|last|last.time.checked_add(dt)!=Some(c.time)){return false;}
                let bars=Arc::make_mut(&mut self.archive);
                bars.push(c);
                if bars.len()>history::MAX_HISTORY {bars.remove(0);self.archive_start=self.archive_start.saturating_sub(1);}
            }
            Err(_) => return false, // A late candle outside the current contiguous run.
        }
        self.refresh_archive_summary();
        true
    }
    pub fn fresh(&self) -> bool {
        self.status == "ready" && self.instrument.is_some() && self.last_book.is_some_and(|t| t.elapsed() <= FRESHNESS) && self.book.valid()
    }
    // Binance update IDs belong to the symbol, not a chart subscription.
    // Demo IDs restart on a new worker and are scoped to its unique generation.
    pub fn execution_key(&self)->Option<(u64,u64)> {
        self.last_book_id.map(|id|(if self.selection.source==Source::Binance{0}else{self.generation},id))
    }
    pub(crate) fn disconnect(&mut self, detail: String) {
        self.status = "reconnecting";
        if self.selection.source==Source::Binance {self.instrument=None;}
        self.detail = detail;
        self.book = Book::default();
        self.last_book = None;
        self.last_book_id = None;
        self.last_book_ms = None;
    }
    // The UI may reuse all bars except the current one while this revision matches.
    // New buckets, REST reloads and corrections to previous bars invalidate the prefix.
    fn load_history(&mut self, candles: Vec<Candle>) {
        self.candles = candles;
        self.history_revision += 1;
    }
    fn insert_candle(&mut self, c: Candle) {
        if !c.valid() || self.candles.first().is_some_and(|first|c.time<first.time) { return; }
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
        self.last_book_ms = None;
        self.status = "waiting";
        self.detail = "Invalid depth snapshot; execution paused".into();
    }
    pub(crate) fn replace_book(&mut self, b: Book, id: u64) {
        if self.last_book_id.is_some_and(|old| id <= old) { return; }
        if !b.valid() { self.last_book_id = Some(id); self.invalidate_book(); return; }
        self.book = b;
        self.last_book_id = Some(id);
        self.last_book = Some(Instant::now());
        self.last_book_ms=Some(now_ms());
        self.status = "ready";
        self.detail = match self.selection.source { Source::Demo => "Synthetic market", Source::Binance => "Binance spot · synchronized depth" }.into();
    }
    fn push_trade(&mut self, trade: Trade) {
        if trade.price <= Decimal::ZERO || trade.quantity <= Decimal::ZERO { return; }
        self.trades.insert(0, trade);
        self.trades.truncate(30);
    }
}
pub type Shared = Arc<Mutex<crate::Engine>>;
pub(crate) fn update(shared: &Shared, generation: u64, f: impl FnOnce(&mut Market)) {
    let mut e = shared.lock().expect("engine lock");
    let selected=e.market.generation==generation;
    let m=if selected {&mut e.market}else{
        let Some(m)=e.background.values_mut().find(|m|m.generation==generation) else{return};
        m
    };
    let old=m.last_book_id;
    f(m);
    if m.fresh() && m.last_book_id!=old {
        let mark = m.book.mid().expect("validated book");
        let source = m.selection.source;
        let symbol = m.selection.symbol.clone();
        let observed=m.last_book_ms.expect("fresh depth timestamp");
        if source==Source::Demo {e.demo_marks.insert(symbol.clone(),mark);}
        e.account_mut(source).mark_at(&symbol,mark,observed);
    }
}
pub(crate) async fn wait_public_rest(shared:&Shared) {
    loop {
        let until=shared.lock().expect("engine lock").rest_retry_until;
        let Some(delay)=until.and_then(|t|t.checked_duration_since(Instant::now())) else{return};
        sleep(delay).await;
    }
}
pub(crate) fn public_cooldown(shared:&Shared,delay:Duration){
    let mut e=shared.lock().expect("engine lock");
    if let Some(until)=Instant::now().checked_add(delay) {
        e.rest_retry_until=Some(e.rest_retry_until.map_or(until,|old|old.max(until)));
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

async fn demo(shared: Shared, sel: Selection, generation: u64, depth_only:bool) {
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
    // Keep the synthetic midpoint continuous across selected/background handoffs.
    let seed=shared.lock().expect("engine lock").demo_marks.get(&sel.symbol).copied();
    if let Some(seed)=seed.and_then(|p|rust_decimal::prelude::ToPrimitive::to_f64(&p)) {
        let scale=seed/price;price=seed;
        for c in &mut candles {c.open*=scale;c.high*=scale;c.low*=scale;c.close*=scale;}
    }
    if !depth_only {update(&shared, generation, |m| { m.load_history(candles); });}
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
            if !depth_only {m.push_trade(Trade { time, price:dec(price), quantity:dec(volume), sell:price<old });}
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
#[cfg(test)]
fn levels(v: &Value) -> Option<Vec<Level>> {
    v.as_array()?.iter().take(20).map(|row| Some(Level { price:decimal(row.get(0)?)?, quantity:decimal(row.get(1)?)? })).collect()
}
pub(crate) fn rest_candle(v: &Value, now: u64) -> Option<Candle> {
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
    #[cfg(test)]
    if channel == "depth20@100ms" {
        if let (Some(bids), Some(asks), Some(id)) = (levels(&data["bids"]), levels(&data["asks"]), data["lastUpdateId"].as_u64()) {
            m.replace_book(Book { bids, asks }, id);
        } else { m.invalidate_book(); }
        return;
    }
    if channel == "trade" {
        if let (Some(price), Some(quantity), Some(time), Some(sell)) = (decimal(&data["p"]),decimal(&data["q"]),data["T"].as_u64(),data["m"].as_bool()) {
            m.push_trade(Trade { price, quantity, time, sell });
        }
    } else if channel.strip_prefix("kline_") == Some(m.selection.interval.as_str()) {
        if let Some(c) = stream_candle(&data["k"]) { m.insert_candle(c); }
    }
}
// Buffer depth events while the public REST request is in flight. Never
// publish the snapshot until a contiguous WebSocket update has bridged it.
const MAX_PENDING_DEPTH: usize = 512;
const MAX_PENDING_CHANGES: usize = 100_000;

async fn depth_snapshot(shared:&Shared,client: &reqwest::Client, rest: &str, symbol: &str) -> Result<DepthBook, (String, Option<Duration>)> {
    wait_public_rest(shared).await;
    let limit = SNAPSHOT_LIMIT.to_string();
    let response = client.get(format!("{rest}/api/v3/depth"))
        .query(&[("symbol",symbol),("limit",limit.as_str())])
        .send().await.map_err(|e| (format!("Depth snapshot: {e}"), None))?;
    if matches!(response.status().as_u16(),418 | 429) {
        let seconds=response.headers().get(reqwest::header::RETRY_AFTER)
            .and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<u64>().ok()).unwrap_or(120).max(60);
        public_cooldown(shared,Duration::from_secs(seconds));
        return Err((format!("Depth snapshot rate limited; retrying after {seconds}s"), Some(Duration::from_secs(seconds))));
    }
    let value = response.error_for_status().map_err(|e| (format!("Depth snapshot: {e}"),None))?
        .json::<Value>().await.map_err(|e| (format!("Depth snapshot response: {e}"),None))?;
    DepthBook::from_snapshot(&value).map_err(|e| (e,None))
}

async fn binance_session(shared: &Shared, sel: &Selection, generation: u64, client: &reqwest::Client, rest: &str, websocket: &str, cache:Option<&HistoryCache>, depth_only:bool) -> Result<(), String> {
    let result = binance_session_inner(shared,sel,generation,client,rest,websocket,cache,depth_only).await;
    if let Err(ref error) = result {
        update(shared,generation,|m|m.disconnect(error.clone()));
    }
    result
}

async fn binance_session_inner(shared: &Shared, sel: &Selection, generation: u64, client: &reqwest::Client, rest: &str, websocket: &str, cache:Option<&HistoryCache>, depth_only:bool) -> Result<(), String> {
    wait_public_rest(shared).await;
    let response = client.get(format!("{rest}/api/v3/exchangeInfo"))
        .query(&[("symbol",sel.symbol.as_str())])
        .send().await.map_err(|e|format!("Instrument metadata: {e}"))?;
    if matches!(response.status().as_u16(),418|429) {
        let seconds=response.headers().get(reqwest::header::RETRY_AFTER)
            .and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<u64>().ok()).unwrap_or(120).max(60);
        public_cooldown(shared,Duration::from_secs(seconds));
        update(shared,generation,|m|m.disconnect(format!("Instrument metadata rate limited; retrying after {seconds}s")));
        sleep(Duration::from_secs(seconds)).await;
        return Err("Exchange rate limit cooldown completed".into());
    }
    let value=response.error_for_status().map_err(|e|format!("Instrument metadata: {e}"))?
        .json::<Value>().await.map_err(|e|format!("Instrument metadata response: {e}"))?;
    let instrument=InstrumentRules::from_exchange_info(&value,&sel.symbol)?;
    update(shared,generation,|m|m.instrument=Some(instrument));
    if !depth_only {
    wait_public_rest(shared).await;
    let response = client.get(format!("{rest}/api/v3/klines"))
        .query(&[("symbol", sel.symbol.as_str()), ("interval",sel.interval.as_str()), ("limit","1000")])
        .send().await.map_err(|e| format!("History: {e}"))?;
    // Respect exchange throttling instead of hammering the endpoint.
    if response.status().as_u16() == 429 || response.status().as_u16() == 418 {
        let seconds = response.headers().get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(120).max(60);
        public_cooldown(shared,Duration::from_secs(seconds));
        update(shared, generation, |m| m.disconnect(format!("Exchange rate limited requests; retrying after {seconds}s")));
        sleep(Duration::from_secs(seconds)).await;
        return Err("Exchange rate limit cooldown completed".into());
    }
    let history = response.error_for_status().map_err(|e| format!("History: {e}"))?
        .json::<Vec<Value>>().await.map_err(|e| format!("History response: {e}"))?;
    let now = now_ms();
    let mut candles: Vec<Candle> = history.iter().filter_map(|v| rest_candle(v, now)).collect();
    let dt=interval_ms(&sel.interval);
    if candles.is_empty() || history.len()!=candles.len() || candles.len()>MAX_CANDLES ||
        candles.iter().zip(&history).any(|(c,row)|c.time%dt!=0 || c.time>now ||
            c.time.checked_add(dt).and_then(|end|end.checked_sub(1))!=row.get(6).and_then(Value::as_u64)) ||
        candles.windows(2).any(|w|w[0].time>=w[1].time) { return Err("Invalid historical candle sequence".into()); }
    // Conservatively exclude the most recent REST bar from research until WS confirms closure.
    if let Some(last) = candles.last_mut() { last.closed = false; }
    let cached=Arc::new(match cache {Some(cache)=>cache.load(sel).await,None=>vec![]});
    // Keep chart/REST reseeds independent of historical download work. Build the
    // potentially large archive outside the market lock, then compare-and-swap
    // against the immutable archive pointer (including concurrent closed bars).
    let rest_bars=Arc::new(candles);
    let dt=interval_ms(&sel.interval);
    loop {
        let prior={
            let e=shared.lock().expect("engine lock");
            if e.market.generation!=generation{return Err("Selection changed".into());}
            e.market.archive.clone()
        };
        let (before,downloaded,recent)=(prior.clone(),cached.clone(),rest_bars.clone());
        let (bars,start)=tokio::task::spawn_blocking(move||{
            let old=history::merge_bounded(&downloaded,&before,dt,now);
            let combined=history::merge_bounded(&old,&recent,dt,now);
            let start=history::continuous_start(&combined,dt);(Arc::new(combined),start)
        }).await.map_err(|e|format!("History merge: {e}"))?;
        let mut e=shared.lock().expect("engine lock");
        let m=&mut e.market;
        if m.generation!=generation{return Err("Selection changed".into());}
        if !Arc::ptr_eq(&m.archive,&prior){continue;}
        m.install_archive(bars,start);
        // Chart displays only the newest contiguous REST segment. The full
        // downloaded archive is served through bounded historical pages.
        let chart_start=history::continuous_start(&rest_bars,dt);
        m.load_history(rest_bars[chart_start..].to_vec());
        m.history_seed+=1;m.trades.clear();
        if let Some(cache)=cache {cache.enqueue(sel,m.archive.clone());}
        break;
    }
    }
    let symbol = sel.symbol.to_ascii_lowercase();
    let url = if depth_only {format!("{websocket}/stream?streams={symbol}@depth@100ms")}
        else {format!("{websocket}/stream?streams={symbol}@depth@100ms/{symbol}@trade/{symbol}@kline_{}",sel.interval)};
    let (mut socket, _) = timeout(Duration::from_secs(15),connect_async(url))
        .await.map_err(|_| "WebSocket connection timeout".to_string())?
        .map_err(|e| format!("WebSocket: {e}"))?;
    update(shared, generation, |m| {
        m.status = "syncing";
        m.detail = "Waiting for differential depth and snapshot".into();
    });
    let mut book: Option<DepthBook> = None;
    let mut pending: Vec<(DepthUpdate, Instant)> = Vec::new();
    let mut pending_changes = 0_usize;
    let snapshot = depth_snapshot(shared,client, rest, &sel.symbol);
    tokio::pin!(snapshot);
    loop {
        tokio::select! {
            result = &mut snapshot, if book.is_none() && !pending.is_empty() => {
                let mut reconciled = match result {
                    Ok(b) => b,
                    Err((message, cooldown)) => {
                        update(shared,generation,|m|m.disconnect(message.clone()));
                        drop(socket);
                        if let Some(delay) = cooldown { sleep(delay).await; }
                        return Err(message);
                    }
                };
                let start = Instant::now();
                let mut latest = None;
                // Only publish after the entire buffered sequence has passed validation.
                for (event, received) in pending.drain(..) {
                    if let Some((id, view)) = reconciled.apply(event)? {
                        latest = Some((id, view, received));
                    }
                }
                if let Some((id, view, received)) = latest {
                    if received.elapsed() <= FRESHNESS {
                        update(shared, generation, |m| {
                            m.replace_book(view,id);
                            m.last_update_ms = Some(now_ms());
                            m.local_us = start.elapsed().as_micros() as u64;
                        });
                    }
                }
                book = Some(reconciled);
            }
            frame = timeout(Duration::from_secs(15),socket.next()) => {
                let frame = frame.map_err(|_| "WebSocket idle timeout".to_string())?
                    .ok_or("WebSocket closed")?.map_err(|e| format!("WebSocket: {e}"))?;
                let start = Instant::now();
                match frame {
                    Message::Ping(payload) => socket.send(Message::Pong(payload)).await.map_err(|e| format!("Pong: {e}"))?,
                    Message::Close(_) => return Err("Exchange closed the connection".into()),
                    Message::Text(text) => {
                        // Malformed combined frames cannot safely be assumed to be non-depth messages.
                        let v = serde_json::from_str::<Value>(text.as_str()).map_err(|e|format!("Invalid market frame: {e}"))?;
                        let stream = v["stream"].as_str().ok_or("Missing market stream")?;
                        let (pair,channel) = stream.split_once('@').ok_or("Invalid market stream")?;
                        if !pair.eq_ignore_ascii_case(&sel.symbol) { return Err("Unexpected stream symbol".into()); }
                        if channel == "depth@100ms" {
                            let event = DepthUpdate::parse(&v["data"],&sel.symbol)?;
                            if let Some(local) = book.as_mut() {
                                if let Some((id, view)) = local.apply(event)? {
                                    update(shared,generation,|m| {
                                        m.replace_book(view,id);
                                        m.last_update_ms = Some(now_ms());
                                        m.local_us = start.elapsed().as_micros() as u64;
                                    });
                                }
                            } else {
                                pending_changes += event.changes();
                                if pending.len() >= MAX_PENDING_DEPTH || pending_changes > MAX_PENDING_CHANGES {
                                    return Err("Depth synchronization buffer exceeded".into());
                                }
                                pending.push((event,start));
                            }
                        } else {
                            if depth_only {return Err("Unexpected background market stream".into());}
                            let mut history_gap=false;
                            update(shared, generation, |m| {
                                if channel.strip_prefix("kline_")==Some(sel.interval.as_str()) {
                                    if let Some(c)=stream_candle(&v["data"]["k"]) {
                                        let dt=interval_ms(&sel.interval);
                                        if c.time%dt!=0 || m.archive.last().is_some_and(|last|c.time>last.time.saturating_add(dt)) {
                                            history_gap=true;
                                            m.disconnect("Candle gap detected; reloading public history".into());
                                            return;
                                        }
                                        if m.archive_candle(c) {
                                            if let Some(cache)=cache {cache.enqueue(sel,m.archive.clone());}
                                        }
                                    }
                                }
                                apply_message(m, stream, &v["data"]);
                                m.last_update_ms = Some(now_ms());
                                m.local_us = start.elapsed().as_micros() as u64;
                            });
                            if history_gap {return Err("Candle gap detected; reloading public history".into());}
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

async fn binance(shared: Shared, sel: Selection, generation: u64, cache:Option<&HistoryCache>,depth_only:bool) {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(12)).build().expect("HTTP client");
    let mut delay = 2;
    loop {
        let began = Instant::now();
        let _ = binance_session(&shared, &sel, generation, &client,
            "https://data-api.binance.vision", "wss://data-stream.binance.vision",cache,depth_only).await;
        if began.elapsed() > Duration::from_secs(60) { delay = 2; }
        sleep(Duration::from_secs(delay)).await;
        delay = (delay*2).min(60);
    }
}
pub async fn run_background(shared:Shared,sel:Selection,generation:u64){
    match sel.source{
        Source::Demo=>demo(shared,sel,generation,true).await,
        Source::Binance=>binance(shared,sel,generation,None,true).await,
    }
}
pub async fn run(shared: Shared, mut config: tokio::sync::watch::Receiver<(Selection,u64)>, cache:HistoryCache) {
    loop {
        let (selection,generation) = config.borrow_and_update().clone();
        let worker = async {
            match selection.source {
                Source::Demo => demo(shared.clone(),selection,generation,false).await,
                Source::Binance => binance(shared.clone(),selection,generation,Some(&cache),false).await,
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
        m.instrument=Some(InstrumentRules::demo());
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
        m.instrument=Some(InstrumentRules::demo());
        m.replace_book(demo_book(100.0),1);
        m.last_book=Some(Instant::now()-Duration::from_secs(4));
        assert!(!m.fresh());
    }
    #[test]
    #[ignore = "opt-in local latency benchmark; run in release mode"]
    fn benchmark_partial_depth() {
        let mut m=Market::new(Selection::default(),1);
        m.instrument=Some(InstrumentRules::demo());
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
        m.instrument=Some(InstrumentRules::demo());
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

#[cfg(test)]
mod feed_tests {
    use super::*;
    use axum::{routing::get,Json,Router};
    use serde_json::json;
    use tokio::sync::Notify;

    async fn until(mut condition: impl FnMut() -> bool) {
        timeout(Duration::from_secs(5), async {
            while !condition() { sleep(Duration::from_millis(5)).await; }
        }).await.expect("fixture condition timed out");
    }
    fn packet(first:u64,last:u64,bids:Value,asks:Value) -> Message {
        Message::Text(json!({
            "stream":"btcusdt@depth@100ms",
            "data":{"e":"depthUpdate","s":"BTCUSDT","U":first,"u":last,"b":bids,"a":asks}
        }).to_string().into())
    }

    #[tokio::test]
    async fn background_depth_matches_without_chart_feed_and_fences_gaps(){
        use crate::paper::{Account,Side};
        let rules=InstrumentRules::from_exchange_info(&crate::instrument::fixture(),"BTCUSDT").unwrap();
        let mut a=Account::default();
        let b=Book{bids:vec![Level{price:Decimal::from(99),quantity:Decimal::from(10)}],
            asks:vec![Level{price:Decimal::from(101),quantity:Decimal::from(10)}]};
        a.execute("BTCUSDT",Side::Buy,Decimal::ONE,&b,(0,1),&rules).unwrap();
        let order=a.place_limit("BTCUSDT",Side::Buy,Decimal::ONE,Decimal::from(101),rules.limit.as_ref().unwrap()).unwrap();
        let selected=Selection{source:Source::Binance,symbol:"ETHUSDT".into(),interval:"5m".into()};
        let sel=Selection::default();
        let mut e=crate::Engine::new(selected,Account::default(),a);
        let generation=e.next_generation();
        e.background.insert(sel.symbol.clone(),Market::new(sel.clone(),generation));
        let shared=Arc::new(Mutex::new(e));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let rest=format!("http://{}",listener.local_addr().unwrap());
        // The fixture deliberately offers no klines or trades endpoint.
        let router=Router::new()
            .route("/api/v3/exchangeInfo",get(||async{Json(crate::instrument::fixture())}))
            .route("/api/v3/depth",get(||async{Json(json!({"lastUpdateId":100,"bids":[["99","5"]],"asks":[["101","4"]]}))}));
        let rest_task=tokio::spawn(async move{axum::serve(listener,router).await.unwrap();});
        let ws_listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws=format!("ws://{}",ws_listener.local_addr().unwrap());
        let engine=shared.clone();
        let session=tokio::spawn(async move{
            binance_session(&engine,&sel,generation,&reqwest::Client::new(),&rest,&ws,None,true).await
        });
        let (stream,_)=timeout(Duration::from_secs(5),ws_listener.accept()).await.unwrap().unwrap();
        let mut socket=tokio_tungstenite::accept_async(stream).await.unwrap();
        socket.send(packet(101,102,json!([["99","7"]]),json!([]))).await.unwrap();
        until(||shared.lock().unwrap().background["BTCUSDT"].fresh()).await;
        {
            let mut e=shared.lock().unwrap();
            assert!(!e.market.fresh());
            let m=&e.background["BTCUSDT"];
            assert!(m.candles.is_empty()&&m.trades.is_empty());
            assert_eq!(m.execution_key(),Some((0,102)));
            let mut cursor=0;
            let (_,candidate)=crate::prepare_resting(&e,&mut cursor).unwrap().unwrap();
            assert_eq!(candidate.snapshot(true).fills[0].order_id,Some(order.id));
            assert!(!candidate.has_open_orders());
            e.binance=candidate;
        }
        socket.send(packet(103,103,json!([["100","8"]]),json!([]))).await.unwrap();
        until(||shared.lock().unwrap().binance.position("BTCUSDT").unwrap().mark==Decimal::new(1005,1)).await;
        let stop_id={
            let mut e=shared.lock().unwrap();
            e.binance.place_protection("BTCUSDT",Decimal::ONE,crate::paper::ProtectionKind::StopLoss,Decimal::from(98),Decimal::from(100),&rules).unwrap().id
        };
        socket.send(packet(104,104,json!([["100","0"],["99","0"],["90","8"]]),json!([]))).await.unwrap();
        until(||shared.lock().unwrap().background["BTCUSDT"].execution_key()==Some((0,104))).await;
        {
            let mut e=shared.lock().unwrap();
            let mut cursor=0;
            let (_,candidate)=crate::prepare_resting(&e,&mut cursor).unwrap().unwrap();
            assert_eq!(candidate.snapshot(true).fills[0].order_id,Some(stop_id));
            assert_eq!(candidate.snapshot(true).fills[0].price,Decimal::from(90));
            e.binance=candidate;
        }
        socket.send(packet(106,106,json!([["100","99"]]),json!([]))).await.unwrap();
        let error=timeout(Duration::from_secs(5),session).await.unwrap().unwrap().unwrap_err();
        assert!(error.contains("gap"));
        {
            let mut e=shared.lock().unwrap();
            assert!(!e.background["BTCUSDT"].fresh());
            assert_eq!(e.tracking()["BTCUSDT"]["status"],"reconnecting");
            e.background.remove("BTCUSDT");
        }
        update(&shared,generation,|_|panic!("Removed background worker must be fenced"));
        rest_task.abort();
    }

    #[tokio::test]
    async fn websocket_snapshot_bridge_and_gap_disable_execution_until_resync() {
        let selection=Selection::default();
        let shared=Arc::new(Mutex::new(crate::Engine::new(selection.clone(),Default::default(),Default::default())));
        let generation=shared.lock().unwrap().market.generation;
        let dir=std::env::temp_dir().join(format!("terminal-history-feed-{}-{}",std::process::id(),now_ms()));
        let (cache,writer)=HistoryCache::start(&dir);
        let snapshot_requested=Arc::new(Notify::new());
        let release_snapshot=Arc::new(Notify::new());
        let rest_listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let rest=format!("http://{}",rest_listener.local_addr().unwrap());
        let rest_router=Router::new()
            .route("/api/v3/exchangeInfo",get(||async {Json(crate::instrument::fixture())}))
            .route("/api/v3/klines",get(||async {
                Json(json!([[0,"100","101","99","100","5",299999],[300000,"100","102","99","101","5",599999],[600000,"101","103","100","102","5",899999]]))
            }))
            .route("/api/v3/depth",get({
                let requested=snapshot_requested.clone();
                let release=release_snapshot.clone();
                move || {
                    let requested=requested.clone();
                    let release=release.clone();
                    async move {
                        requested.notify_one();
                        release.notified().await;
                        Json(json!({"lastUpdateId":100,"bids":[["99","5"]],"asks":[["101","4"]]}))
                    }
                }
            }));
        let rest_task=tokio::spawn(async move { axum::serve(rest_listener,rest_router).await.unwrap(); });
        let ws_listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_base=format!("ws://{}",ws_listener.local_addr().unwrap());

        for attempt in 0..2 {
            let engine=shared.clone();
            let sel=selection.clone();
            let rest=rest.clone();
            let ws_base=ws_base.clone();
            let session_cache=cache.clone();
            let task=tokio::spawn(async move {
                binance_session(&engine,&sel,generation,&reqwest::Client::new(),&rest,&ws_base,Some(&session_cache),false).await
            });
            let (stream,_)=timeout(Duration::from_secs(5),ws_listener.accept()).await.unwrap().unwrap();
            let mut socket=tokio_tungstenite::accept_async(stream).await.unwrap();
            socket.send(packet(98,99,json!([["99","999"]]),json!([]))).await.unwrap();
            timeout(Duration::from_secs(5),snapshot_requested.notified()).await.unwrap();
            assert!(!shared.lock().unwrap().market.fresh());
            socket.send(packet(100,102,json!([["99","7"]]),json!([]))).await.unwrap();
            release_snapshot.notify_one();
            until(||shared.lock().unwrap().market.fresh()).await;
            {
                let engine=shared.lock().unwrap();
                assert_eq!(engine.market.last_book_id,Some(102));
                assert_eq!(engine.market.instrument.as_ref().unwrap().quantity_step,Decimal::new(1,5));
                assert_eq!(engine.market.book.bids[0].quantity,Decimal::from(7));
            }
            if attempt==0 {
                assert_eq!(shared.lock().unwrap().market.research_bars,2);
                socket.send(Message::Text(json!({"stream":"btcusdt@kline_5m","data":{"k":{"t":600000,"o":"101","h":"104","l":"100","c":"103","v":"6","x":true}}}).to_string().into())).await.unwrap();
                until(||shared.lock().unwrap().market.research_bars==3).await;
                // The missing ID 103 must cause the feed to invalidate the book.
                socket.send(packet(104,105,json!([["99","500"]]),json!([]))).await.unwrap();
            } else {
                // Prior confirmed history survives a reconnect and overlapping REST response.
                assert_eq!(shared.lock().unwrap().market.research_bars,3);
                assert_eq!(shared.lock().unwrap().market.archive.last().unwrap().close,103.);
                // Missing expected candle at 900000 must invalidate the execution book.
                socket.send(Message::Text(json!({"stream":"btcusdt@kline_5m","data":{"k":{"t":1200000,"o":"101","h":"104","l":"100","c":"103","v":"6","x":false}}}).to_string().into())).await.unwrap();
            }
            let message=timeout(Duration::from_secs(5),task).await.unwrap().unwrap().unwrap_err();
            assert!(message.contains("gap"));
            let engine=shared.lock().unwrap();
            assert!(!engine.market.fresh());
            assert!(engine.market.book.bids.is_empty());
            assert!(engine.market.instrument.is_none());
            assert_eq!(engine.market.selection.source,Source::Binance);
        }
        rest_task.abort();
        drop(cache);
        writer.await.unwrap();
        let bytes=std::fs::read(dir.join("history-v1/BTCUSDT-5m.json")).unwrap();
        let cached:Vec<Candle>=serde_json::from_slice(&bytes).unwrap();
        assert_eq!(cached.len(),3);
        assert_eq!(cached.last().unwrap().close,103.);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
