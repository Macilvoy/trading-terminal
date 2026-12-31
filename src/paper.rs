//! A local, in-memory spot simulator; no exchange credentials or order endpoints.
use crate::market::{Book, Level, now_ms};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const FEE_BPS: i64 = 10; // assumption, not an actual account fee tier
pub const INITIAL_CASH: i64 = 10_000;
pub const MAX_ORDER_NOTIONAL: i64 = 2_500;
pub const MAX_QUANTITY: i64 = 1_000_000;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all="snake_case")]
pub enum Side { Buy, Sell }
#[derive(Debug, Clone, Default, Serialize)]
pub struct Position {
    pub quantity: Decimal,
    pub cost: Decimal, // remaining cost basis, including buy fees
    pub mark: Decimal,
    pub mark_time: u64,
}
#[derive(Debug, Clone, Serialize)]
pub struct Fill {
    pub id:u64, pub time:u64, pub symbol:String, pub side:Side,
    pub quantity:Decimal, pub price:Decimal, pub notional:Decimal,
    pub fee:Decimal, pub realized:Decimal,
}
#[derive(Debug, Clone, Serialize)]
pub struct AccountView {
    pub cash: Decimal,
    pub equity: Decimal,
    pub realized: Decimal,
    pub fees: Decimal,
    pub positions: BTreeMap<String,Position>,
    pub fills: Vec<Fill>,
}
#[derive(Debug)]
pub struct Account {
    cash:Decimal,
    realized:Decimal,
    fees:Decimal,
    positions:BTreeMap<String,Position>,
    fills:Vec<Fill>,
    next_id:u64,
    last_book:Option<(u64,u64)>, // (selection generation, snapshot id)
}
impl Default for Account {
    fn default() -> Self {
        Self { cash:Decimal::from(INITIAL_CASH), realized:Decimal::ZERO, fees:Decimal::ZERO,
            positions:BTreeMap::new(), fills:vec![], next_id:1, last_book:None }
    }
}
impl Account {
    pub fn mark(&mut self,symbol:&str,price:Decimal) {
        if let Some(p)=self.positions.get_mut(symbol) { p.mark=price; p.mark_time=now_ms(); }
    }
    pub fn view(&self)->AccountView {
        AccountView { cash:self.cash, equity:self.cash+self.positions.values().map(|p|p.quantity*p.mark).sum::<Decimal>(),
            realized:self.realized, fees:self.fees, positions:self.positions.clone(), fills:self.fills.clone() }
    }
    pub fn execute(&mut self, symbol:&str, side:Side, quantity:Decimal, book:&Book, book_key:(u64,u64)) -> Result<Fill,String> {
        if quantity <= Decimal::ZERO || quantity > Decimal::from(MAX_QUANTITY) || quantity.scale() > 8 {
            return Err("Quantity must be positive, at most 1,000,000, with up to eight decimals".into());
        }
        if !book.valid() { return Err("Order book is unavailable".into()); }
        if self.last_book == Some(book_key) { return Err("Wait for the next order book snapshot".into()); }
        let levels=match side { Side::Buy=>&book.asks, Side::Sell=>&book.bids };
        let notional=walk_book(quantity,levels)?;
        if notional <= Decimal::ZERO || notional > Decimal::from(MAX_ORDER_NOTIONAL) {
            return Err(format!("Simulated maximum order notional is {MAX_ORDER_NOTIONAL} USDT"));
        }
        let fee=(notional*Decimal::new(FEE_BPS,4)).round_dp(8);
        let mut realized=Decimal::ZERO;
        let mark=book.mid().ok_or("Invalid order book")?;
        match side {
            Side::Buy => {
                let total=notional+fee;
                if total>self.cash { return Err("Insufficient simulated USDT".into()); }
                self.cash-=total;
                let p=self.positions.entry(symbol.into()).or_default();
                p.quantity+=quantity; p.cost+=total; p.mark=mark; p.mark_time=now_ms();
            }
            Side::Sell => {
                let p=self.positions.get_mut(symbol).ok_or("No simulated position to sell")?;
                if p.quantity<quantity { return Err("Insufficient simulated asset balance".into()); }
                let basis=if p.quantity==quantity { p.cost } else { (p.cost*quantity/p.quantity).round_dp(8) };
                let net=notional-fee;
                realized=net-basis;
                self.cash+=net;
                self.realized+=realized;
                p.quantity-=quantity; p.cost-=basis; p.mark=mark; p.mark_time=now_ms();
                if p.quantity==Decimal::ZERO { self.positions.remove(symbol); }
            }
        }
        self.fees+=fee;
        let fill=Fill { id:self.next_id, time:now_ms(), symbol:symbol.to_owned(), side, quantity,
            price:(notional/quantity).round_dp(8), notional, fee, realized };
        self.next_id+=1;
        self.last_book=Some(book_key);
        self.fills.insert(0,fill.clone());
        self.fills.truncate(200);
        Ok(fill)
    }
}
fn walk_book(quantity:Decimal, levels:&[Level])->Result<Decimal,String> {
    let mut remaining=quantity;
    let mut cost=Decimal::ZERO;
    for l in levels {
        let take=remaining.min(l.quantity);
        cost=cost.checked_add(take.checked_mul(l.price).ok_or("Notional overflow")?).ok_or("Notional overflow")?;
        remaining-=take;
        if remaining==Decimal::ZERO { return Ok(cost.round_dp(8)); }
    }
    Err("Insufficient visible liquidity; simulated order not filled".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn d(n:i64)->Decimal { Decimal::from(n) }
    fn book()->Book {
        Book { bids:vec![Level{price:d(99),quantity:d(20)}], asks:vec![Level{price:d(101),quantity:d(2)},Level{price:d(102),quantity:d(20)}] }
    }
    #[test] fn sweep_multiple_levels_and_fees() {
        let mut a=Account::default();
        let b=book();
        let f=a.execute("BTCUSDT",Side::Buy,d(3),&b,(1,1)).unwrap();
        assert_eq!(f.notional,d(304));
        assert_eq!(f.fee,Decimal::new(304,3));
        assert_eq!(a.view().cash,Decimal::new(9695696,3));
        let s=a.execute("BTCUSDT",Side::Sell,d(3),&b,(1,2)).unwrap();
        assert_eq!(s.realized,Decimal::new(-7601,3));
        assert!(a.view().positions.is_empty());
    }
    #[test] fn bad_orders_are_atomic() {
        let mut a=Account::default();
        let b=book();
        assert!(a.execute("BTCUSDT",Side::Sell,d(1),&b,(1,1)).is_err());
        assert!(a.execute("BTCUSDT",Side::Buy,d(50),&b,(1,1)).is_err());
        assert!(a.execute("BTCUSDT",Side::Buy,d(-1),&b,(1,1)).is_err());
        assert_eq!(a.view().cash,d(INITIAL_CASH));
        a.execute("BTCUSDT",Side::Buy,d(1),&b,(1,1)).unwrap();
        assert!(a.execute("BTCUSDT",Side::Buy,d(1),&b,(1,1)).is_err());
    }
}
