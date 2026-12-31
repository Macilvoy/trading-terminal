//! On-demand, cached public 24-hour market statistics. Independent of the active book.
use crate::market::{now_ms,valid_symbol};
use serde::{Deserialize,Serialize};
use std::time::{Duration,Instant};
#[derive(Clone,Debug,Deserialize,Serialize)]
#[serde(rename_all="camelCase")]
pub struct Ticker {
    pub symbol:String,pub last_price:String,pub price_change_percent:String,
    pub quote_volume:String,pub high_price:String,pub low_price:String,
}
impl Ticker {
    fn valid(&self)->bool {
        valid_symbol(&self.symbol) && [&self.last_price,&self.quote_volume,&self.high_price,&self.low_price,&self.price_change_percent].iter()
            .all(|v|v.parse::<f64>().is_ok_and(|n|n.is_finite()))
            && self.last_price.parse::<f64>().is_ok_and(|n|n>0.0)
    }
}
#[derive(Clone,Debug,Default,Serialize)]
pub struct View { pub rows:Vec<Ticker>,pub updated_ms:Option<u64>,pub error:Option<String> }
#[derive(Default)]
pub struct Cache { view:View,next:Option<Instant> }
impl Cache {
    pub async fn read(&mut self,client:&reqwest::Client)->View {
        if self.next.is_some_and(|t|t>Instant::now()){return self.view.clone();}
        self.next=Some(Instant::now()+Duration::from_secs(30));
        match client.get("https://data-api.binance.vision/api/v3/ticker/24hr").send().await {
            Ok(response)=>{
                if [418,429].contains(&response.status().as_u16()){
                    let seconds=response.headers().get(reqwest::header::RETRY_AFTER).and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<u64>().ok()).unwrap_or(120).max(60);
                    self.next=Some(Instant::now()+Duration::from_secs(seconds));
                    self.view.error=Some(format!("Exchange throttled screener; retry after {seconds}s"));
                }else{
                    match response.error_for_status(){
                        Ok(response)=>match response.json::<Vec<Ticker>>().await{
                            Ok(mut rows)=>{
                                rows.retain(Ticker::valid);
                                rows.sort_by(|a,b|b.quote_volume.parse::<f64>().unwrap_or(0.0).total_cmp(&a.quote_volume.parse::<f64>().unwrap_or(0.0)));
                                rows.truncate(500);
                                self.view=View{rows,updated_ms:Some(now_ms()),error:None};
                            }
                            Err(e)=>self.view.error=Some(format!("Ticker response: {e}")),
                        },
                        Err(e)=>self.view.error=Some(format!("Ticker request: {e}")),
                    }
                }
            }
            Err(e)=>self.view.error=Some(format!("Ticker connection: {e}")),
        }
        self.view.clone()
    }
}
