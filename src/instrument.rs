//! Public spot instrument constraints, intersected with the local simulator's limits.
use rust_decimal::{Decimal, prelude::ToPrimitive};
use serde::Serialize;
use serde_json::Value;
use std::str::FromStr;

const UNIT: i64 = 100_000_000;

#[derive(Debug, Clone, Serialize)]
pub struct InstrumentRules {
    pub price_tick: Decimal,
    pub quantity_step: Decimal,
    pub min_quantity: Decimal,
    pub max_quantity: Decimal,
    pub min_notional: Decimal,
    pub max_notional: Option<Decimal>,
}

impl InstrumentRules {
    pub fn demo() -> Self {
        Self { price_tick: Decimal::new(1,8), quantity_step: Decimal::new(1,8),
            min_quantity: Decimal::new(1,8), max_quantity: Decimal::from(crate::paper::MAX_QUANTITY),
            min_notional: Decimal::ZERO, max_notional: None }
    }

    pub fn from_exchange_info(value: &Value, symbol: &str) -> Result<Self,String> {
        let symbols = value["symbols"].as_array().ok_or("Missing exchange symbols")?;
        let s = symbols.iter().find(|s| s["symbol"].as_str()==Some(symbol)).ok_or("Requested symbol is unavailable")?;
        if s["status"].as_str()!=Some("TRADING") || s["isSpotTradingAllowed"].as_bool()!=Some(true)
            || s["quoteAsset"].as_str()!=Some("USDT")
            || !s["orderTypes"].as_array().is_some_and(|a| a.iter().any(|t|t.as_str()==Some("MARKET"))) {
            return Err("Symbol is not available for spot USDT market orders".into());
        }
        let precision = s["baseAssetPrecision"].as_u64().ok_or("Missing base asset precision")?.min(8) as u32;
        let filters = s["filters"].as_array().ok_or("Missing symbol filters")?;
        let mut rules=Self::demo();
        rules.quantity_step=Decimal::new(1,precision);
        let mut seen=std::collections::BTreeSet::new();
        for f in filters {
            let kind=f["filterType"].as_str().ok_or("Missing filter type")?;
            if !seen.insert(kind) {return Err(format!("Duplicate filter {kind}"));}
            match kind {
                "PRICE_FILTER" => {
                    rules.price_tick=field(f,"tickSize")?;
                    // A market order has no submitted price; tick is display metadata.
                }
                "LOT_SIZE" | "MARKET_LOT_SIZE" => {
                    let min=field(f,"minQty")?;
                    let max=field(f,"maxQty")?;
                    let step=field(f,"stepSize")?;
                    if kind=="LOT_SIZE" && (step.is_zero() || max.is_zero()) {
                        return Err("Invalid LOT_SIZE".into());
                    }
                    if max>Decimal::ZERO && max<min {return Err("Invalid quantity bounds".into());}
                    rules.min_quantity=rules.min_quantity.max(min);
                    if max>Decimal::ZERO {rules.max_quantity=rules.max_quantity.min(max);}
                    if step>Decimal::ZERO { rules.quantity_step=common_step(rules.quantity_step,step)?; }
                }
                "MIN_NOTIONAL" => {
                    let min=field(f,"minNotional")?;
                    if flag(f,"applyToMarket")? {rules.min_notional=rules.min_notional.max(min);}
                }
                "NOTIONAL" => {
                    let min=field(f,"minNotional")?;
                    let max=field(f,"maxNotional")?;
                    if max<min {return Err("Invalid notional bounds".into());}
                    if flag(f,"applyMinToMarket")? {rules.min_notional=rules.min_notional.max(min);}
                    if flag(f,"applyMaxToMarket")? {
                        if max.is_zero(){return Err("Invalid maximum notional".into());}
                        rules.max_notional=Some(max);
                    }
                }
                _ => {} // Resting orders and exchange/account-level filters are not simulated.
            }
        }
        if !seen.contains("PRICE_FILTER") || !seen.contains("LOT_SIZE") || !seen.contains("MARKET_LOT_SIZE") {
            return Err("Required market filters are missing".into());
        }
        rules.min_quantity=rules.min_quantity.max(rules.quantity_step);
        if rules.floor_quantity(rules.max_quantity)<rules.min_quantity
            || rules.max_notional.is_some_and(|max| max<rules.min_notional) {
            return Err("No permitted simulated order size".into());
        }
        Ok(rules)
    }

    pub fn floor_quantity(&self, quantity: Decimal) -> Decimal {
        if quantity<=Decimal::ZERO {return Decimal::ZERO;}
        // Remainder arithmetic avoids rounding a quotient up near the grid.
        (quantity - quantity % self.quantity_step).normalize()
    }
    pub fn validate_quantity(&self, quantity: Decimal) -> Result<(),String> {
        if quantity<=Decimal::ZERO || quantity<self.min_quantity || quantity>self.max_quantity {
            return Err(format!("Quantity must be between {} and {}",self.min_quantity,self.max_quantity));
        }
        if quantity.normalize().scale()>8 || quantity % self.quantity_step != Decimal::ZERO {
            return Err(format!("Quantity must be a multiple of {}",self.quantity_step));
        }
        Ok(())
    }
    pub fn validate_notional(&self, notional: Decimal) -> Result<(),String> {
        if notional<self.min_notional {return Err(format!("Estimated order value must be at least {} USDT",self.min_notional));}
        if self.max_notional.is_some_and(|max|notional>max) {
            return Err(format!("Estimated order value exceeds {} USDT",self.max_notional.unwrap()));
        }
        Ok(())
    }
}

fn field(f:&Value,key:&str)->Result<Decimal,String>{
    let n=f[key].as_str().and_then(|s|Decimal::from_str(s).ok()).ok_or_else(||format!("Invalid {key}"))?.normalize();
    if n<Decimal::ZERO || n>Decimal::from(1_000_000_000_000_000_i64) {return Err(format!("Unsupported {key}"));}
    Ok(n)
}
fn flag(f:&Value,key:&str)->Result<bool,String>{
    f[key].as_bool().ok_or_else(||format!("Invalid {key}"))
}
fn common_step(a:Decimal,b:Decimal)->Result<Decimal,String>{
    fn units(d:Decimal)->Option<i64>{
        let n=d.checked_mul(Decimal::from(UNIT))?;
        if n.fract()!=Decimal::ZERO {return None;}
        n.to_i64().filter(|x|*x>0)
    }
    let a=units(a).ok_or("Unsupported quantity precision")?;
    let b=units(b).ok_or("Unsupported quantity precision")?;
    let (mut x,mut y)=(a,b);
    while y!=0 { (x,y)=(y,x%y); }
    let lcm=(a/x).checked_mul(b).ok_or("Invalid combined quantity step")?;
    Ok(Decimal::new(lcm,8).normalize())
}

#[cfg(test)]
pub fn fixture() -> Value {
    serde_json::from_str(include_str!("../tests/fixtures/exchange_info.json")).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn parses_spot_shape_and_zero_market_step() {
        let r=InstrumentRules::from_exchange_info(&fixture(),"BTCUSDT").unwrap();
        assert_eq!(r.quantity_step,Decimal::new(1,5));
        assert_eq!(r.price_tick,Decimal::new(1,2));
        assert_eq!(r.min_notional,Decimal::from(5));
        assert_eq!(r.max_quantity,Decimal::from(10));
        assert!(r.validate_quantity(Decimal::new(123456,6)).is_err());
        assert_eq!(r.floor_quantity(Decimal::new(123456,6)),Decimal::new(12345,5));
    }
    #[test]
    fn intersects_different_steps_and_market_notional_flags() {
        let mut v=fixture();
        v["symbols"][0]["filters"][1]["stepSize"]=json!("0.002");
        v["symbols"][0]["filters"][2]["stepSize"]=json!("0.003");
        v["symbols"][0]["filters"][3]["applyMinToMarket"]=json!(false);
        v["symbols"][0]["filters"][3]["applyMaxToMarket"]=json!(true);
        let r=InstrumentRules::from_exchange_info(&v,"BTCUSDT").unwrap();
        assert_eq!(r.quantity_step,Decimal::new(6,3));
        assert_eq!(r.min_notional,Decimal::ZERO);
        assert!(r.validate_notional(Decimal::from(10001)).is_err());
        assert!(r.validate_quantity(Decimal::new(9,3)).is_err());
        assert!(r.validate_quantity(Decimal::new(12,3)).is_ok());
    }
    #[test]
    fn rejects_missing_halted_malformed_or_wrong_symbol() {
        let mut v=fixture();
        assert!(InstrumentRules::from_exchange_info(&v,"ETHUSDT").is_err());
        v["symbols"][0]["status"]=json!("BREAK");
        assert!(InstrumentRules::from_exchange_info(&v,"BTCUSDT").is_err());
        v["symbols"][0]["status"]=json!("TRADING");
        v["symbols"][0]["filters"][1]["stepSize"]=json!("0.000000001");
        assert!(InstrumentRules::from_exchange_info(&v,"BTCUSDT").is_err());
        v["symbols"][0]["filters"]=json!([]);
        assert!(InstrumentRules::from_exchange_info(&v,"BTCUSDT").is_err());
    }
}
