//! A local spot simulator; no exchange credentials or order endpoints.
use crate::market::{Book, Level, now_ms};
use crate::instrument::{InstrumentRules, LimitRules};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const FEE_BPS: i64 = 10; // assumption, not an actual account fee tier
pub const INITIAL_CASH: i64 = 10_000;
pub const MAX_ORDER_NOTIONAL: i64 = 2_500;
pub const MAX_QUANTITY: i64 = 1_000_000;
pub const MAX_OPEN_ORDERS: usize = 100;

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
    #[serde(default)]
    pub order_id:Option<u64>,
}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct LimitOrder {
    pub id:u64, pub time:u64, pub symbol:String,pub side:Side,
    pub quantity:Decimal,pub remaining:Decimal,pub price:Decimal,
}
fn next_order_id()->u64 {1}
fn limit_cost(q:Decimal,p:Decimal)->Decimal {
    let notional=q*p;
    notional + notional*Decimal::new(FEE_BPS,4)
}
#[derive(Debug, Clone, Serialize)]
pub struct AccountView {
    pub cash: Decimal,
    pub available_cash:Decimal,
    pub reserved_cash:Decimal,
    pub available_assets:BTreeMap<String,Decimal>,
    pub open_orders:Vec<LimitOrder>,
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
    #[serde(default)]
    open_orders:Vec<LimitOrder>,
    #[serde(default="next_order_id")]
    next_order_id:u64,
    #[serde(skip)]
    last_book:BTreeMap<String,(u64,u64)>, // per symbol: (feed epoch, snapshot id)
}
impl Default for Account {
    fn default() -> Self {
        Self { cash:Decimal::from(INITIAL_CASH), realized:Decimal::ZERO, fees:Decimal::ZERO,
            positions:BTreeMap::new(), fills:vec![], next_id:1, open_orders:vec![], next_order_id:1, last_book:BTreeMap::new() }
    }
}
impl Account {
    pub fn mark_at(&mut self,symbol:&str,price:Decimal,time:u64) {
        if let Some(p)=self.positions.get_mut(symbol) {
            if time>=p.mark_time {p.mark=price;p.mark_time=time;}
        }
    }
    pub fn merge_marks(&mut self,prior:&Account) {
        for (symbol,p) in &prior.positions {self.mark_at(symbol,p.mark,p.mark_time);}
    }
    // Orders first (in placement order), then held assets. Only valid source
    // symbols are admitted by the supervisor; deduplication preserves priority.
    pub fn tracked_symbols(&self)->Vec<String>{
        let mut seen=std::collections::BTreeSet::new();
        self.open_orders.iter().map(|o|&o.symbol).chain(self.positions.keys())
            .filter(|s|seen.insert((**s).clone())).cloned().collect()
    }
    pub fn book_used(&self,symbol:&str,key:(u64,u64))->bool{
        self.last_book.get(symbol).is_some_and(|old|old.0==key.0 && old.1>=key.1)
    }
    fn check_book_capacity(&self,symbol:&str)->Result<(),String>{
        if self.last_book.len()>=4096 && !self.last_book.contains_key(symbol) {
            return Err("Session execution tracking limit reached; restart the paper terminal".into());
        }
        Ok(())
    }
    pub fn session_value(&self, symbol: &str) -> Decimal {
        self.realized + self.positions.get(symbol)
            .map(|p| p.mark * p.quantity - p.cost).unwrap_or_default()
    }
    pub fn position(&self, symbol: &str) -> Option<&Position> { self.positions.get(symbol) }
    #[cfg(test)]
    pub fn view(&self)->AccountView { self.snapshot(true) }
    pub fn snapshot(&self, include_fills: bool)->AccountView {
        AccountView { cash:self.cash, available_cash:self.available_cash(), reserved_cash:self.reserved_cash(),
            available_assets:self.positions.keys().map(|s|(s.clone(),self.available_quantity(s))).collect(),
            open_orders:self.open_orders.clone(), equity:self.cash+self.positions.values().map(|p|p.quantity*p.mark).sum::<Decimal>(),
            realized:self.realized, fees:self.fees, positions:self.positions.clone(), fills:if include_fills {self.fills.clone()} else {Vec::new()} }
    }
    pub fn fill_id(&self) -> u64 { self.next_id - 1 }
    pub fn quantity(&self,symbol:&str)->Decimal {
        self.positions.get(symbol).map(|p|p.quantity).unwrap_or_default()
    }
    pub fn reserved_cash(&self)->Decimal {
        self.open_orders.iter().filter(|o|o.side==Side::Buy).map(|o|limit_cost(o.remaining,o.price)).sum()
    }
    pub fn available_cash(&self)->Decimal {(self.cash-self.reserved_cash()).max(Decimal::ZERO)}
    pub fn available_quantity(&self,symbol:&str)->Decimal {
        let reserved:Decimal=self.open_orders.iter().filter(|o|o.side==Side::Sell && o.symbol==symbol).map(|o|o.remaining).sum();
        (self.quantity(symbol)-reserved).max(Decimal::ZERO)
    }
    pub fn has_open_orders(&self)->bool {!self.open_orders.is_empty()}
    pub fn has_orders_for(&self,symbol:&str)->bool {self.open_orders.iter().any(|o|o.symbol==symbol)}
    pub fn can_match_limit(&self,symbol:&str,book:&Book,rules:&LimitRules)->bool{
        self.open_orders.iter().any(|o|o.symbol==symbol&&rules.validate_price(o.price).is_ok()&&
            match o.side {
                Side::Buy=>book.asks.first().is_some_and(|l|l.price<=o.price),
                Side::Sell=>book.bids.first().is_some_and(|l|l.price>=o.price)
            })
    }
    pub fn max_limit_quantity(&self,symbol:&str,side:Side,price:Decimal,rules:&LimitRules,percent:u32)->Decimal {
        if rules.validate_price(price).is_err() || !(1..=100).contains(&percent){return Decimal::ZERO;}
        let cap=rules.max_notional.unwrap_or(Decimal::from(MAX_ORDER_NOTIONAL)).min(Decimal::from(MAX_ORDER_NOTIONAL));
        let mut upper=rules.max_quantity.min(Decimal::from(MAX_QUANTITY));
        if side==Side::Sell {upper=upper.min(self.available_quantity(symbol));}
        let mut lo=0;let mut hi=(rules.floor_quantity(upper)/rules.quantity_step).to_i64().unwrap_or(0);
        let cash=self.available_cash();
        while lo<hi {
            let mid=lo+(hi-lo+1)/2;let q=Decimal::from(mid)*rules.quantity_step;
            if q*price<=cap && (side==Side::Sell || limit_cost(q,price)<=cash){lo=mid;}else{hi=mid-1;}
        }
        let q=rules.floor_quantity(Decimal::from(lo)*rules.quantity_step*Decimal::new(percent as i64,2));
        if rules.validate(q,price).is_ok(){q}else{Decimal::ZERO}
    }
    pub fn place_limit(&mut self,symbol:&str,side:Side,quantity:Decimal,price:Decimal,rules:&LimitRules)->Result<LimitOrder,String>{
        if self.open_orders.len()>=MAX_OPEN_ORDERS{return Err("Too many open paper orders".into());}
        rules.validate(quantity,price)?;
        if quantity>Decimal::from(MAX_QUANTITY) || quantity*price>Decimal::from(MAX_ORDER_NOTIONAL) {
            return Err(format!("Simulated maximum order notional is {MAX_ORDER_NOTIONAL} USDT"));
        }
        match side {
            Side::Buy if limit_cost(quantity,price)>self.available_cash()=>return Err("Insufficient available USDT (open orders reserve funds)".into()),
            Side::Sell if quantity>self.available_quantity(symbol)=>return Err("Insufficient available asset balance (open orders reserve assets)".into()),
            _=>{}
        }
        let order=LimitOrder{id:self.next_order_id,time:now_ms(),symbol:symbol.into(),side,quantity,remaining:quantity,price};
        self.next_order_id=self.next_order_id.checked_add(1).ok_or("Order id overflow")?;
        self.open_orders.push(order.clone());
        Ok(order)
    }
    pub fn cancel_limit(&mut self,id:u64)->Result<LimitOrder,String>{
        let index=self.open_orders.iter().position(|o|o.id==id).ok_or("Open paper order not found (it may already be filled)")?;
        Ok(self.open_orders.remove(index))
    }
    // One execution per observed book key across manual, strategy and resting orders.
    // Crossing displayed opposite depth only; no queue-position or passive-touch model.
    pub fn match_limit(&mut self,symbol:&str,book:&Book,key:(u64,u64),rules:&LimitRules)->Result<Option<Fill>,String>{
        if !book.valid() || self.book_used(symbol,key){return Ok(None);}
        let mark=book.mid().ok_or("Invalid order book")?;
        // FIFO among eligible local orders. Skip nonmarketable orders; never consume
        // the same displayed snapshot again after a successful simulated fill.
        for index in 0..self.open_orders.len(){
            let o=self.open_orders[index].clone();
            if o.symbol!=symbol || rules.validate_price(o.price).is_err(){continue;}
            let levels=match o.side {Side::Buy=>&book.asks,Side::Sell=>&book.bids};
            let allowed=|l:&Level|match o.side{Side::Buy=>l.price<=o.price,Side::Sell=>l.price>=o.price};
            let visible:Decimal=levels.iter().take_while(|l|allowed(l)).map(|l|l.quantity).sum();
            let quantity=rules.floor_quantity(o.remaining.min(visible));
            if quantity<=Decimal::ZERO {continue;}
            let mut unfilled=quantity;
            let mut notional=Decimal::ZERO;
            for l in levels.iter().take_while(|l|allowed(l)) {
                let take=unfilled.min(l.quantity);
                notional+=take*l.price;
                unfilled-=take;
                if unfilled.is_zero(){break;}
            }
            if !unfilled.is_zero() || notional<=Decimal::ZERO{continue;}
            // Exact fee arithmetic for resting fragments preserves the reserve
            // invariant; rounding every tiny fragment independently could overdraw.
            let fee=notional*Decimal::new(FEE_BPS,4);
            let fill=self.apply_fill(symbol,o.side,quantity,notional,fee,mark,key,Some(o.id))?;
            self.open_orders[index].remaining-=quantity;
            if self.open_orders[index].remaining.is_zero(){self.open_orders.remove(index);}
            return Ok(Some(fill));
        }
        Ok(None)
    }
    pub fn max_quantity(&self,symbol:&str,side:Side,book:&Book,rules:&InstrumentRules)->Decimal {
        if !book.valid() { return Decimal::ZERO; }
        let levels=match side { Side::Buy=>&book.asks, Side::Sell=>&book.bids };
        let visible=levels.iter().map(|l|l.quantity).sum::<Decimal>();
        let mut upper=visible.min(rules.max_quantity).min(Decimal::from(MAX_QUANTITY));
        if side==Side::Sell { upper=upper.min(self.available_quantity(symbol)); }
        let cash=self.available_cash();
        let mut lo=0_i64;
        let mut hi=(rules.floor_quantity(upper)/rules.quantity_step).to_i64().unwrap_or(0);
        while lo<hi {
            let mid=lo+(hi-lo+1)/2;
            let q=Decimal::from(mid)*rules.quantity_step;
            let allowed=walk_book(q,levels).is_ok_and(|cost| {
                cost<=Decimal::from(MAX_ORDER_NOTIONAL)
                    && rules.max_notional.map_or(true, |max|cost<=max)
                    && (side==Side::Sell || cost+(cost*Decimal::new(FEE_BPS,4)).round_dp(8)<=cash)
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
        if rules.validate_quantity(q).is_err() || (side==Side::Sell && q>self.available_quantity(symbol)) {return Decimal::ZERO;}
        if walk_book(q,levels).is_ok_and(|cost| cost>Decimal::ZERO && rules.validate_notional(cost).is_ok()) {q} else {Decimal::ZERO}
    }
    pub fn execute(&mut self, symbol:&str, side:Side, quantity:Decimal, book:&Book, book_key:(u64,u64), rules:&InstrumentRules) -> Result<Fill,String> {
        if quantity <= Decimal::ZERO || quantity > Decimal::from(MAX_QUANTITY) || quantity.normalize().scale() > 8 {
            return Err("Quantity must be positive, at most 1,000,000, with up to eight decimals".into());
        }
        rules.validate_quantity(quantity)?;
        if !book.valid() { return Err("Order book is unavailable".into()); }
        if self.book_used(symbol,book_key) { return Err("Wait for the next order book snapshot".into()); }
        let levels=match side { Side::Buy=>&book.asks, Side::Sell=>&book.bids };
        let notional=walk_book(quantity,levels)?;
        rules.validate_notional(notional)?;
        if notional <= Decimal::ZERO || notional > Decimal::from(MAX_ORDER_NOTIONAL) {
            return Err(format!("Simulated maximum order notional is {MAX_ORDER_NOTIONAL} USDT"));
        }
        let fee=(notional*Decimal::new(FEE_BPS,4)).round_dp(8);
        let mark=book.mid().ok_or("Invalid order book")?;
        if side==Side::Buy && notional+fee>self.available_cash(){return Err("Insufficient available simulated USDT".into());}
        if side==Side::Sell && quantity>self.available_quantity(symbol){return Err("Insufficient available simulated asset balance".into());}
        self.apply_fill(symbol,side,quantity,notional,fee,mark,book_key,None)
    }
    fn apply_fill(&mut self,symbol:&str,side:Side,quantity:Decimal,notional:Decimal,fee:Decimal,mark:Decimal,book_key:(u64,u64),order_id:Option<u64>)->Result<Fill,String>{
        self.check_book_capacity(symbol)?;
        let mut realized=Decimal::ZERO;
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
                let basis=if p.quantity==quantity { p.cost } else { (p.cost*quantity/p.quantity).round_dp(8).min(p.cost) };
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
            price:(notional/quantity).round_dp(8), notional, fee, realized,order_id };
        self.next_id+=1;
        self.last_book.insert(symbol.into(),book_key);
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
    #[test] fn book_consumption_is_per_symbol_and_monotonic_across_handoffs(){
        let mut a=Account::default();let rules=InstrumentRules::demo();let limit=rules.limit.as_ref().unwrap();
        let b=book();
        a.place_limit("BTCUSDT",Side::Buy,d(3),d(101),limit).unwrap();
        a.place_limit("ETHUSDT",Side::Buy,d(3),d(101),limit).unwrap();
        assert!(a.match_limit("BTCUSDT",&b,(0,10),limit).unwrap().is_some());
        assert!(a.match_limit("ETHUSDT",&b,(0,10),limit).unwrap().is_some());
        // Interleaved symbols do not release the previous symbol's snapshot.
        assert!(a.match_limit("BTCUSDT",&b,(0,10),limit).unwrap().is_none());
        assert!(a.match_limit("BTCUSDT",&b,(0,9),limit).unwrap().is_none());
        assert!(a.execute("BTCUSDT",Side::Buy,d(1),&b,(0,10),&rules).is_err());
        assert!(a.match_limit("BTCUSDT",&b,(0,11),limit).unwrap().is_some());
        assert!(a.match_limit("ETHUSDT",&b,(0,11),limit).unwrap().is_some());
        assert!(!a.has_open_orders());
    }
    #[test] fn merging_marks_does_not_roll_back_newer_asset_values(){
        let rules=InstrumentRules::demo();let b=book();
        let mut a=Account::default();
        a.execute("BTCUSDT",Side::Buy,d(1),&b,(1,1),&rules).unwrap();
        a.execute("ETHUSDT",Side::Buy,d(1),&b,(1,1),&rules).unwrap();
        let mut candidate=a.clone();
        let t=now_ms()+10;
        a.mark_at("BTCUSDT",d(110),t);a.mark_at("ETHUSDT",d(200),t);
        candidate.mark_at("ETHUSDT",d(210),t+1);
        candidate.merge_marks(&a);
        assert_eq!(candidate.position("BTCUSDT").unwrap().mark,d(110));
        assert_eq!(candidate.position("ETHUSDT").unwrap().mark,d(210));
    }
    #[test] fn limit_buy_reserves_partially_fills_and_improves_price() {
        let mut a=Account::default();
        let rules=InstrumentRules::demo();
        let limit=rules.limit.as_ref().unwrap();
        let o=a.place_limit("BTCUSDT",Side::Buy,d(3),d(101),limit).unwrap();
        assert_eq!(a.reserved_cash(),Decimal::new(303303,3));
        let available=a.available_cash();
        assert_eq!(a.view().equity,d(INITIAL_CASH));
        let b=book();
        assert!(a.match_limit("ETHUSDT",&b,(1,1),limit).unwrap().is_none());
        let f=a.match_limit("BTCUSDT",&b,(1,1),limit).unwrap().unwrap();
        assert_eq!(f.order_id,Some(o.id));assert_eq!(f.quantity,d(2));assert_eq!(f.price,d(101));
        assert_eq!(a.available_cash(),available);
        assert_eq!(a.view().open_orders[0].remaining,d(1));
        assert!(a.match_limit("BTCUSDT",&b,(1,1),limit).unwrap().is_none());
        assert!(a.execute("BTCUSDT",Side::Buy,d(1),&b,(1,1),&rules).is_err());
        let b2=Book{bids:vec![Level{price:d(99),quantity:d(3)}],asks:vec![Level{price:d(100),quantity:d(3)}]};
        let f=a.match_limit("BTCUSDT",&b2,(1,2),limit).unwrap().unwrap();
        assert_eq!(f.price,d(100));assert_eq!(f.quantity,d(1));
        assert_eq!(a.quantity("BTCUSDT"),d(3));
        assert_eq!(a.reserved_cash(),Decimal::ZERO);
        assert!(a.available_cash()>available);
        assert!(!a.has_open_orders());
    }
    #[test] fn sell_reservation_partial_cancel_and_no_double_spending() {
        let mut a=Account::default();let rules=InstrumentRules::demo();let limit=rules.limit.as_ref().unwrap();
        let b=book();a.execute("BTCUSDT",Side::Buy,d(4),&b,(1,1),&rules).unwrap();
        let o=a.place_limit("BTCUSDT",Side::Sell,d(3),d(99),limit).unwrap();
        assert_eq!(a.available_quantity("BTCUSDT"),d(1));
        assert!(a.place_limit("BTCUSDT",Side::Sell,d(2),d(99),limit).is_err());
        assert!(a.execute("BTCUSDT",Side::Sell,d(2),&b,(1,2),&rules).is_err());
        let b2=Book{bids:vec![Level{price:d(100),quantity:d(1)},Level{price:d(98),quantity:d(10)}],
            asks:vec![Level{price:d(101),quantity:d(3)}]};
        let fill=a.match_limit("BTCUSDT",&b2,(1,2),limit).unwrap().unwrap();
        assert_eq!(fill.price,d(100));assert_eq!(fill.quantity,d(1));
        assert_eq!(a.available_quantity("BTCUSDT"),d(1));
        assert_eq!(a.cancel_limit(o.id).unwrap().remaining,d(2));
        assert_eq!(a.available_quantity("BTCUSDT"),d(3));
        assert!(a.cancel_limit(o.id).is_err());
    }
    #[test] fn reserved_cash_is_shared_across_symbols_and_migrates_old_ledgers() {
        let mut a=Account::default();a.cash=d(500);
        let rules=InstrumentRules::demo();let limit=rules.limit.as_ref().unwrap();
        a.place_limit("BTCUSDT",Side::Buy,d(4),d(100),limit).unwrap();
        assert_eq!(a.available_cash(),Decimal::new(996,1));
        assert!(a.place_limit("ETHUSDT",Side::Buy,d(1),d(100),limit).is_err());
        assert!(a.execute("ETHUSDT",Side::Buy,d(1),&book(),(1,1),&rules).is_err());
        let maximum=a.max_limit_quantity("ETHUSDT",Side::Buy,d(100),limit,100);
        assert!(maximum>Decimal::ZERO && maximum<Decimal::ONE);
        a.place_limit("ETHUSDT",Side::Buy,maximum,d(100),limit).unwrap();
        assert!(a.available_cash()>=Decimal::ZERO);
        let restored:Account=serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(restored.view().open_orders.len(),2);assert_eq!(restored.available_cash(),a.available_cash());
        let mut old=serde_json::to_value(Account::default()).unwrap();
        old.as_object_mut().unwrap().remove("open_orders");old.as_object_mut().unwrap().remove("next_order_id");
        let restored:Account=serde_json::from_value(old).unwrap();
        assert_eq!(restored.available_cash(),d(INITIAL_CASH));assert!(!restored.has_open_orders());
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
