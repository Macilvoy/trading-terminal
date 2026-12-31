//! Deterministic reconciliation of public Binance Spot depth updates.
//! A REST snapshot and a contiguous WebSocket sequence establish the local book.
//! Keep the known price range of truncated snapshots, and resync if it no
//! longer covers the execution window. Only the best twenty levels leave here.
use crate::market::{Book, Level};
use rust_decimal::Decimal;
use serde_json::Value;
use std::collections::BTreeMap;

pub const SNAPSHOT_LIMIT: usize = 1000;
const MAX_LEVELS_PER_SIDE: usize = 10_000;
const EXECUTION_DEPTH: usize = 20;

#[derive(Debug)]
pub struct DepthUpdate {
    pub first: u64,
    pub last: u64,
    bids: Vec<Level>,
    asks: Vec<Level>,
}

fn parse_levels(v: &Value, limit: usize, deletion: bool) -> Result<Vec<Level>, String> {
    let rows = v.as_array().ok_or("Missing depth levels")?;
    if rows.len() > limit {
        return Err("Depth message exceeds local limit".into());
    }
    let max = Decimal::from(1_000_000_000_i64);
    rows.iter().map(|row| {
        let pair = row.as_array().filter(|r| r.len() == 2).ok_or("Invalid depth row")?;
        let parse = |v: &Value| -> Result<Decimal, String> {
            v.as_str().ok_or("Expected decimal string")?.parse().map_err(|_| "Invalid depth decimal".into())
        };
        let price = parse(&pair[0])?;
        let quantity = parse(&pair[1])?;
        if price <= Decimal::ZERO || price > max || quantity < Decimal::ZERO
            || quantity > max || (!deletion && quantity.is_zero()) {
            return Err("Invalid depth price or quantity".into());
        }
        Ok(Level { price, quantity })
    }).collect()
}

impl DepthUpdate {
    pub fn parse(v: &Value, symbol: &str) -> Result<Self, String> {
        if v["e"].as_str() != Some("depthUpdate") || v["s"].as_str() != Some(symbol) {
            return Err("Depth message type or symbol mismatch".into());
        }
        let first = v["U"].as_u64().ok_or("Missing first depth ID")?;
        let last = v["u"].as_u64().ok_or("Missing final depth ID")?;
        if first == 0 || first > last {
            return Err("Invalid depth update sequence".into());
        }
        Ok(Self {
            first, last,
            bids: parse_levels(&v["b"], MAX_LEVELS_PER_SIDE, true)?,
            asks: parse_levels(&v["a"], MAX_LEVELS_PER_SIDE, true)?,
        })
    }
    pub fn changes(&self) -> usize { self.bids.len() + self.asks.len() }
}

#[derive(Debug)]
pub struct DepthBook {
    last: u64,
    bids: BTreeMap<Decimal, Decimal>,
    asks: BTreeMap<Decimal, Decimal>,
    // Outside these bounds, levels omitted by the REST limit may exist.
    bid_floor: Option<Decimal>,
    ask_ceiling: Option<Decimal>,
}

impl DepthBook {
    pub fn from_snapshot(v: &Value) -> Result<Self, String> {
        let last = v["lastUpdateId"].as_u64().filter(|id| *id > 0).ok_or("Missing snapshot update ID")?;
        let bids = parse_levels(&v["bids"], SNAPSHOT_LIMIT, false)?;
        let asks = parse_levels(&v["asks"], SNAPSHOT_LIMIT, false)?;
        if !(Book { bids: bids.clone(), asks: asks.clone() }).valid() {
            return Err("Invalid initial depth snapshot".into());
        }
        let bid_floor = (bids.len() == SNAPSHOT_LIMIT).then(|| bids.last().unwrap().price);
        let ask_ceiling = (asks.len() == SNAPSHOT_LIMIT).then(|| asks.last().unwrap().price);
        Ok(Self {
            last,
            bids: bids.into_iter().map(|l| (l.price, l.quantity)).collect(),
            asks: asks.into_iter().map(|l| (l.price, l.quantity)).collect(),
            bid_floor, ask_ceiling,
        })
    }

    fn replace(map: &mut BTreeMap<Decimal, Decimal>, levels: Vec<Level>, known: impl Fn(Decimal) -> bool) {
        for l in levels {
            if !known(l.price) { continue; }
            if l.quantity.is_zero() { map.remove(&l.price); }
            else { map.insert(l.price, l.quantity); }
        }
    }

    /// Updates use absolute quantities. An old or replayed event cannot advance freshness.
    /// On any Err, the caller must discard this reconciler and pause execution.
    pub fn apply(&mut self, event: DepthUpdate) -> Result<Option<(u64, Book)>, String> {
        if event.last <= self.last { return Ok(None); }
        if event.first > self.last.saturating_add(1) {
            return Err(format!("Depth sequence gap: last {}, incoming {}-{}", self.last, event.first, event.last));
        }
        let floor = self.bid_floor;
        let ceiling = self.ask_ceiling;
        Self::replace(&mut self.bids, event.bids, |p| floor.is_none_or(|f| p >= f));
        Self::replace(&mut self.asks, event.asks, |p| ceiling.is_none_or(|c| p <= c));
        if self.bids.len() > MAX_LEVELS_PER_SIDE || self.asks.len() > MAX_LEVELS_PER_SIDE {
            return Err("Local depth memory limit reached".into());
        }
        if (floor.is_some() && self.bids.len() < EXECUTION_DEPTH)
            || (ceiling.is_some() && self.asks.len() < EXECUTION_DEPTH) {
            return Err("Known depth no longer covers the execution window".into());
        }
        let level = |(&price, &quantity): (&Decimal, &Decimal)| Level { price, quantity };
        let book = Book {
            bids: self.bids.iter().rev().take(EXECUTION_DEPTH).map(level).collect(),
            asks: self.asks.iter().take(EXECUTION_DEPTH).map(level).collect(),
        };
        if !book.valid() { return Err("Reconciled book is empty or crossed".into()); }
        self.last = event.last;
        Ok(Some((self.last, book)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn seed() -> DepthBook {
        DepthBook::from_snapshot(&json!({
            "lastUpdateId":100,"bids":[["99","5"],["98","3"]],"asks":[["101","4"],["102","5"]]
        })).unwrap()
    }
    fn event(first:u64,last:u64,bids:Value,asks:Value) -> DepthUpdate {
        DepthUpdate::parse(&json!({"e":"depthUpdate","s":"BTCUSDT","U":first,"u":last,"b":bids,"a":asks}),"BTCUSDT").unwrap()
    }
    #[test]
    fn bridge_absolute_changes_and_deletions() {
        let mut book=seed();
        assert!(book.apply(event(97,100,json!([]),json!([]))).unwrap().is_none());
        let (id,view)=book.apply(event(98,103,json!([["99","7"],["98","0"],["100","2"]]),json!([["101","0"],["103","8"]]))).unwrap().unwrap();
        assert_eq!(id,103);
        assert_eq!(view.bids.iter().map(|l|(l.price,l.quantity)).collect::<Vec<_>>(),vec![(Decimal::from(100),Decimal::from(2)),(Decimal::from(99),Decimal::from(7))]);
        assert_eq!(view.asks[0].price,Decimal::from(102));
        assert!(book.apply(event(101,103,json!([["99","999"]]),json!([]))).unwrap().is_none());
        let (_,next)=book.apply(event(104,104,json!([]),json!([]))).unwrap().unwrap();
        assert_eq!(next.bids[1].quantity,Decimal::from(7));
    }
    #[test]
    fn gap_crossed_and_malformed_events_fail_closed() {
        assert!(seed().apply(event(102,103,json!([]),json!([]))).unwrap_err().contains("gap"));
        assert!(seed().apply(event(101,101,json!([["101","1"]]),json!([]))).is_err());
        for (bids,first,last,symbol) in [
            (json!([["99","-1"]]),101,101,"BTCUSDT"),
            (json!([["0","1"]]),101,101,"BTCUSDT"),
            (json!([]),105,104,"BTCUSDT"),
            (json!([]),101,101,"ETHUSDT"),
        ] {
            assert!(DepthUpdate::parse(&json!({"e":"depthUpdate","s":symbol,"U":first,"u":last,"b":bids,"a":[]}),"BTCUSDT").is_err());
        }
    }
    #[test]
    fn truncated_snapshot_never_invents_deeper_levels() {
        let bids:Vec<_>=(1..=SNAPSHOT_LIMIT).rev().map(|p|[p.to_string(),"1".into()]).collect();
        let asks:Vec<_>=(2000..2000+SNAPSHOT_LIMIT).map(|p|[p.to_string(),"1".into()]).collect();
        let mut book=DepthBook::from_snapshot(&json!({"lastUpdateId":10,"bids":bids,"asks":asks})).unwrap();
        let (_,v)=book.apply(event(11,11,json!([]),json!([["5000","100"]]))).unwrap().unwrap();
        assert_eq!(v.bids.len(),20);
        assert_eq!(v.asks.len(),20);
        let remove:Vec<_>=(20..=SNAPSHOT_LIMIT).map(|p|[p.to_string(),"0".into()]).collect();
        assert!(book.apply(event(12,12,json!(remove),json!([]))).unwrap_err().contains("execution window"));
    }

    #[test]
    #[ignore = "opt-in synthetic release-mode benchmark"]
    fn benchmark_diff_depth() {
        use std::time::Instant;
        let bids:Vec<_>=(1..=SNAPSHOT_LIMIT).rev().map(|p|[p.to_string(),"1".into()]).collect();
        let asks:Vec<_>=(2000..2000+SNAPSHOT_LIMIT).map(|p|[p.to_string(),"1".into()]).collect();
        let mut book=DepthBook::from_snapshot(&json!({"lastUpdateId":1,"bids":bids,"asks":asks})).unwrap();
        let mut samples=Vec::with_capacity(100_000);
        for i in 2..100_002 {
            let packet=format!(r#"{{"e":"depthUpdate","s":"BTCUSDT","U":{i},"u":{i},"b":[["1000","2"],["999","3"]],"a":[["2000","5"],["2001","4"]]}}"#);
            let t=Instant::now();
            let value=serde_json::from_str(&packet).unwrap();
            book.apply(DepthUpdate::parse(&value,"BTCUSDT").unwrap()).unwrap().unwrap();
            samples.push(t.elapsed().as_nanos());
        }
        samples.sort_unstable();
        println!("Diff depth parse + reconcile + top 20 (100k synthetic events; 1000 levels per side): p50={} ns, p95={} ns, p99={} ns",samples[49_999],samples[94_999],samples[98_999]);
    }
}
