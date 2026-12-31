//! Selected-market, opt-in paper strategy runner. Always uses the same local broker.
use crate::research::Rules;
use serde::Serialize;
#[derive(Clone,Debug,Default,Serialize)]
pub struct Automation {
    pub running:bool,
    pub generation:u64,
    pub market:String,
    pub rules:Option<Rules>,
    pub last_candle:Option<u64>,
    pub executions:u64,
    pub message:String,
}
impl Automation {
    pub fn stop(&mut self,message:impl Into<String>) {self.running=false;self.message=message.into();}
}
