//! Bounded background depth subscriptions for held assets and open orders.
//! Chart selection remains independent; only the active paper source runs.
use crate::market::{self,Market,Selection,Shared};
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::task::{AbortHandle,JoinSet};

pub const MAX_BACKGROUND:usize=8;

pub fn desired(engine:&crate::Engine)->Vec<String>{
    let sel=&engine.market.selection;
    engine.account(sel.source).tracked_symbols().into_iter().filter(|s|
        s!=&sel.symbol && (Selection{source:sel.source,symbol:s.clone(),interval:"5m".into()}).valid()
    ).take(MAX_BACKGROUND).collect()
}

// The supervisor owns every worker. Removing the corresponding Market state
// first fences late callbacks; JoinSet aborts all children on shutdown.
pub async fn run(shared:Shared){
    let mut tasks:JoinSet<()>=JoinSet::new();
    let mut workers:BTreeMap<String,(u64,AbortHandle)>=BTreeMap::new();
    loop {
        while tasks.try_join_next().is_some(){}
        let spawn={
            let mut e=shared.lock().expect("engine lock");
            let wanted=desired(&e);
            // Keep workers through timeframe changes; remove them on source
            // change, selection promotion, or when their last holding/order ends.
            let source=e.market.selection.source;
            e.background.retain(|symbol,m|wanted.contains(symbol)&&m.selection.source==source
                && workers.get(symbol).is_some_and(|(id,h)|*id==m.generation&&!h.is_finished()));
            workers.retain(|symbol,(id,h)|{
                let keep=e.background.get(symbol).is_some_and(|m|m.generation==*id);
                if !keep {h.abort();}
                keep
            });
            // At most one new connection per tick (including reconnecting
            // a failed worker). Per-session retry backoff is in market.rs.
            wanted.into_iter().find(|s|!e.background.contains_key(s)).map(|symbol|{
                let generation=e.next_generation();
                let selection=Selection{source,symbol:symbol.clone(),interval:"5m".into()};
                e.background.insert(symbol.clone(),Market::new(selection.clone(),generation));
                (symbol,selection,generation)
            })
        };
        if let Some((symbol,selection,generation))=spawn {
            let handle=tasks.spawn(market::run_background(shared.clone(),selection,generation));
            workers.insert(symbol,(generation,handle));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::{Engine,market::{Source,Selection},instrument::InstrumentRules,paper::{Account,Side}};
    use rust_decimal::Decimal;
    #[test]
    fn open_orders_first_and_bounded_unique_markets(){
        let mut a=Account::default();
        let rules=InstrumentRules::demo();
        for n in 0..12 {
            a.place_limit(&format!("COIN{n}USDT"),Side::Buy,Decimal::ONE,Decimal::ONE,rules.limit.as_ref().unwrap()).unwrap();
        }
        a.place_limit("COIN0USDT",Side::Buy,Decimal::ONE,Decimal::ONE,rules.limit.as_ref().unwrap()).unwrap();
        let e=Engine::new(Selection{source:Source::Binance,symbol:"COIN1USDT".into(),interval:"5m".into()},Account::default(),a);
        let v=desired(&e);
        assert_eq!(v.len(),MAX_BACKGROUND);
        assert_eq!(v[0],"COIN0USDT");
        assert_eq!(v[1],"COIN2USDT");
        assert!(!v.contains(&"COIN1USDT".into()));
    }
}
