//! Selected-market, opt-in paper strategy runner. Always uses the same local broker.
use crate::research::Rules;
use serde::Serialize;
use rust_decimal::Decimal;
#[derive(Clone,Debug,Default,Serialize)]
pub struct Automation {
    pub running:bool,
    pub loss_limit:Decimal,
    pub session_pnl:Decimal,
    #[serde(skip)]
    pub baseline:Decimal,
    pub generation:u64,
    pub market:String,
    pub rules:Option<Rules>,
    pub last_candle:Option<u64>,
    pub executions:u64,
    pub message:String,
}
impl Automation {
    pub fn check_loss(&mut self, value: Decimal) -> bool {
        self.session_pnl = value - self.baseline;
        if self.loss_limit > Decimal::ZERO && self.session_pnl <= -self.loss_limit {
            self.stop("Session loss limit reached. Check the portfolio for any open paper position.");
            return true;
        }
        false
    }
    pub fn stop(&mut self,message:impl Into<String>) {self.running=false;self.message=message.into();}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loss_guard_measures_from_start_and_stops_at_limit() {
        let mut runner = Automation { running:true, baseline:Decimal::from(-200),
            loss_limit:Decimal::from(10), ..Default::default() };
        assert!(!runner.check_loss(Decimal::from(-209)));
        assert!(runner.check_loss(Decimal::from(-210)));
        assert!(!runner.running);
        assert_eq!(runner.session_pnl, Decimal::from(-10));
        let mut disabled = Automation {running:true, ..Default::default()};
        assert!(!disabled.check_loss(Decimal::from(-1000)));
    }
}
