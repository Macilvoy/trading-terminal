//! A local spot simulator; no exchange credentials or order endpoints.
use crate::market::{Book, Level, now_ms};
use crate::instrument::InstrumentRules;
use rust_decimal::{Decimal, prelude::ToPrimitive};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const FEE_BPS: i64 = 10; // assumption, not an actual account fee tier
pub const INITIAL_CASH: i64 = 10_000;
pub const MAX_ORDER_NOTIONAL: i64 = 2_500;
pub const MAX_QUANTITY: i64 = 1_000_000;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all="snake_case")]
pub enum Side { Buy, Sell }
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Position {
    pub quantity: Decimal,
    pub cost: Decimal, // remaining cost basis, including buy fees
    pub mark: Decimal,
    pub mark_time: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    cash:Decimal,
    realized:Decimal,
    fees:Decimal,
    positions:BTreeMap<String,Position>,
    fills:Vec<Fill>,
    next_id:u64,
    #[serde(skip)]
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
    pub fn session_value(&self, symbol: &str) -> Decimal {
        self.realized + self.positions.get(symbol)
            .map(|p| p.mark * p.quantity - p.cost).unwrap_or_default()
    }
    pub fn position(&self, symbol: &str) -> Option<&Position> { self.positions.get(symbol) }
    #[cfg(test)]
    pub fn view(&self)->AccountView { self.snapshot(true) }
    pub fn snapshot(&self, include_fills: bool)->AccountView {
        AccountView { cash:self.cash, equity:self.cash+self.positions.values().map(|p|p.quantity*p.mark).sum::<Decimal>(),
            realized:self.realized, fees:self.fees, positions:self.positions.clone(), fills:if include_fills {self.fills.clone()} else {Vec::new()} }
    }
    pub fn fill_id(&self) -> u64 { self.next_id - 1 }
    pub fn quantity(&self,symbol:&str)->Decimal {
        self.positions.get(symbol).map(|p|p.quantity).unwrap_or_default()
    }
    pub fn max_quantity(&self,symbol:&str,side:Side,book:&Book,rules:&InstrumentRules)->Decimal {
        if !book.valid() { return Decimal::ZERO; }
        let levels=match side { Side::Buy=>&book.asks, Side::Sell=>&book.bids };
        let visible=levels.iter().map(|l|l.quantity).sum::<Decimal>();
        let mut upper=visible.min(rules.max_quantity).min(Decimal::from(MAX_QUANTITY));
        if side==Side::Sell { upper=upper.min(self.quantity(symbol)); }
        let mut lo=0_i64;
        let mut hi=(rules.floor_quantity(upper)/rules.quantity_step).to_i64().unwrap_or(0);
        while lo<hi {
            let mid=lo+(hi-lo+1)/2;
            let q=Decimal::from(mid)*rules.quantity_step;
            let allowed=walk_book(q,levels).is_ok_and(|cost| {
                cost<=Decimal::from(MAX_ORDER_NOTIONAL)
                    && rules.max_notional.map_or(true, |max|cost<=max)
                    && (side==Side::Sell || cost+(cost*Decimal::new(FEE_BPS,4)).round_dp(8)<=self.cash)
            });
            if allowed { lo=mid; } else { hi=mid-1; }
        }
        let q=(Decimal::from(lo)*rules.quantity_step).normalize();
        self.permitted_fraction(symbol,side,book,rules,q,Decimal::ONE)
    }
    // Percentage sizing rounds down to the exchange grid. Below-minimum sizes return zero.
    pub fn permitted_fraction(&self, symbol:&str, side:Side, book:&Book, rules:&InstrumentRules, maximum:Decimal, fraction:Decimal)->Decimal {
        let q=rules.floor_quantity(maximum*fraction);
        let levels=match side {Side::Buy=>&book.asks,Side::Sell=>&book.bids};
        if rules.validate_quantity(q).is_err() || (side==Side::Sell && q>self.quantity(symbol)) {return Decimal::ZERO;}
        if walk_book(q,levels).is_ok_and(|cost| cost>Decimal::ZERO && rules.validate_notional(cost).is_ok()) {q} else {Decimal::ZERO}
    }
    pub fn execute(&mut self, symbol:&str, side:Side, quantity:Decimal, book:&Book, book_key:(u64,u64), rules:&InstrumentRules) -> Result<Fill,String> {
        if quantity <= Decimal::ZERO || quantity > Decimal::from(MAX_QUANTITY) || quantity.normalize().scale() > 8 {
            return Err("Quantity must be positive, at most 1,000,000, with up to eight decimals".into());
        }
        rules.validate_quantity(quantity)?;
        if !book.valid() { return Err("Order book is unavailable".into()); }
        if self.last_book == Some(book_key) { return Err("Wait for the next order book snapshot".into()); }
        let levels=match side { Side::Buy=>&book.asks, Side::Sell=>&book.bids };
        let notional=walk_book(quantity,levels)?;
        rules.validate_notional(notional)?;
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
        let f=a.execute("BTCUSDT",Side::Buy,d(3),&b,(1,1),&InstrumentRules::demo()).unwrap();
        assert_eq!(f.notional,d(304));
        assert_eq!(f.fee,Decimal::new(304,3));
        assert_eq!(a.view().cash,Decimal::new(9695696,3));
        let s=a.execute("BTCUSDT",Side::Sell,d(3),&b,(1,2),&InstrumentRules::demo()).unwrap();
        assert_eq!(s.realized,Decimal::new(-7601,3));
        assert!(a.view().positions.is_empty());
    }
    #[test] fn max_quantity_respects_balance_depth_fee_cap_and_holdings() {
        let mut a=Account::default(); let b=book();
        assert_eq!(a.max_quantity("BTCUSDT",Side::Sell,&b,&InstrumentRules::demo()),Decimal::ZERO);
        let max=a.max_quantity("BTCUSDT",Side::Buy,&b,&InstrumentRules::demo());
        assert_eq!(max,d(22)); // total visible depth is below the notional limit
        a.execute("BTCUSDT",Side::Buy,max,&b,(1,1),&InstrumentRules::demo()).unwrap();
        assert_eq!(a.max_quantity("BTCUSDT",Side::Sell,&b,&InstrumentRules::demo()),d(20)); // visible bids cap the sale
        let mut low=Account::default(); low.cash=d(101);
        let q=low.max_quantity("BTCUSDT",Side::Buy,&b,&InstrumentRules::demo());
        assert!(q<d(1) && q>Decimal::ZERO);
        low.execute("BTCUSDT",Side::Buy,q,&b,(1,1),&InstrumentRules::demo()).unwrap();
        assert!(low.cash>=Decimal::ZERO);
        let rich=Book{asks:vec![Level{price:d(100),quantity:d(100)}],bids:vec![Level{price:d(99),quantity:d(100)}]};
        assert_eq!(Account::default().max_quantity("BTCUSDT",Side::Buy,&rich,&InstrumentRules::demo()),d(25));
    }
    #[test] fn exchange_grid_notional_and_dust() {
        let mut a=Account::default();
        let b=book();
        let mut rules=InstrumentRules::from_exchange_info(&crate::instrument::fixture(),"BTCUSDT").unwrap();
        rules.quantity_step=Decimal::new(3,2);
        rules.min_quantity=rules.quantity_step;
        rules.max_quantity=Decimal::new(104,2);
        rules.min_notional=Decimal::from(10);
        assert_eq!(a.max_quantity("BTCUSDT",Side::Buy,&b,&rules),Decimal::new(102,2));
        let small=a.permitted_fraction("BTCUSDT",Side::Buy,&b,&rules,Decimal::new(102,2),Decimal::new(5,2));
        assert_eq!(small,Decimal::ZERO);
        assert!(a.execute("BTCUSDT",Side::Buy,Decimal::new(1,1),&b,(1,1),&rules).is_err());
        assert!(a.execute("BTCUSDT",Side::Buy,Decimal::new(3,2),&b,(1,1),&rules).is_err());
        assert_eq!(a.view().cash,d(INITIAL_CASH));
        a.execute("BTCUSDT",Side::Buy,Decimal::new(12,2),&b,(1,1),&rules).unwrap();
        rules.quantity_step=Decimal::new(5,2);
        rules.min_quantity=rules.quantity_step;
        // A ten-unit sale at 99 USDT is worth only 9.90 USDT.
        assert_eq!(a.max_quantity("BTCUSDT",Side::Sell,&b,&rules),Decimal::ZERO);
        assert_eq!(a.quantity("BTCUSDT"),Decimal::new(12,2));
    }
    #[test] fn bad_orders_are_atomic() {
        let mut a=Account::default();
        let b=book();
        assert!(a.execute("BTCUSDT",Side::Sell,d(1),&b,(1,1),&InstrumentRules::demo()).is_err());
        assert!(a.execute("BTCUSDT",Side::Buy,d(50),&b,(1,1),&InstrumentRules::demo()).is_err());
        assert!(a.execute("BTCUSDT",Side::Buy,d(-1),&b,(1,1),&InstrumentRules::demo()).is_err());
        assert_eq!(a.view().cash,d(INITIAL_CASH));
        a.execute("BTCUSDT",Side::Buy,d(1),&b,(1,1),&InstrumentRules::demo()).unwrap();
        assert!(a.execute("BTCUSDT",Side::Buy,d(1),&b,(1,1),&InstrumentRules::demo()).is_err());
    }
}
