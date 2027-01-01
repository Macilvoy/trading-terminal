//! Deterministic, closed-candle research and signals shared with the paper strategy runner.
use crate::market::Candle;
use serde::{Deserialize,Serialize};

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Strategy { #[default] Sma, Ema, Rsi, Breakout }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Signal { Enter, Exit, Hold }
fn default_allocation()->f64 { 100.0 }
#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Rules {
    #[serde(default)] pub strategy:Strategy,
    pub fast:usize,
    pub slow:usize,
    #[serde(default="default_allocation")] pub allocation_pct:f64,
    #[serde(default)] pub stop_loss_pct:f64,
    #[serde(default)] pub take_profit_pct:f64,
}
impl Rules {
    pub fn validate(&self)->Result<(),String> {
        if self.fast<2 || self.slow<=self.fast || self.slow>200 || (self.strategy==Strategy::Rsi && self.slow>100) {
            return Err("Require 2 ≤ first parameter < second ≤ 200 (100 for RSI)".into());
        }
        if !(0.1..=100.0).contains(&self.allocation_pct) || !(0.0..=100.0).contains(&self.stop_loss_pct) || !(0.0..=100.0).contains(&self.take_profit_pct) {
            return Err("Invalid allocation or stop/take percentage".into());
        }
        Ok(())
    }
    pub fn warmup(&self)->usize { if self.strategy==Strategy::Rsi {15} else {self.slow+1} }
}
#[derive(Debug,Clone,Serialize)]
pub struct Point { pub time:u64, pub equity:f64, pub benchmark:f64 }
#[derive(Debug,Serialize)]
pub struct ResearchFill { pub time:u64, pub side:&'static str, pub price:f64, pub quantity:f64, pub fee:f64, pub pnl:f64 }
#[derive(Debug,Serialize)]
pub struct Report {
    pub bars:usize, pub final_equity:f64, pub net_return_pct:f64, pub benchmark_pct:f64,
    pub max_drawdown_pct:f64, pub fees:f64, pub trades:usize, pub completed_trades:usize,
    pub win_rate_pct:f64, pub curve:Vec<Point>, pub fills:Vec<ResearchFill>,
}
pub fn sma(values:&[f64], period:usize)->Vec<Option<f64>> {
    if period==0 { return vec![None;values.len()]; }
    let mut sum=0.0;
    values.iter().enumerate().map(|(i,&x)| {
        sum+=x;
        if i>=period { sum-=values[i-period]; }
        (i+1>=period).then(||sum/period as f64)
    }).collect()
}
pub fn ema(values:&[f64],period:usize)->Vec<Option<f64>> {
    if period==0 { return vec![None;values.len()]; }
    let k=2.0/(period as f64+1.0);
    let mut value=0.0;
    values.iter().enumerate().map(|(i,&x)| {
        if i<period {value+=x/period as f64;} else {value=x*k+value*(1.0-k);}
        (i+1>=period).then_some(value)
    }).collect()
}
fn rsi(values:&[f64],period:usize)->Vec<Option<f64>> {
    let mut gain=0.0; let mut loss=0.0;
    values.iter().enumerate().map(|(i,&x)| {
        if i==0 || period==0 {return None;}
        let d=x-values[i-1];
        if i<=period {gain+=d.max(0.0)/period as f64;loss+=(-d).max(0.0)/period as f64;}
        else {
            gain=(gain*(period-1) as f64+d.max(0.0))/period as f64;
            loss=(loss*(period-1) as f64+(-d).max(0.0))/period as f64;
        }
        (i>=period).then(||if gain==0.0 && loss==0.0 {50.0}else if loss==0.0{100.0}else{100.0-100.0/(1.0+gain/loss)})
    }).collect()
}
fn signals(bars:&[&Candle],rules:&Rules)->Vec<Signal> {
    let prices:Vec<_>=bars.iter().map(|b|b.close).collect();
    match rules.strategy {
        Strategy::Sma|Strategy::Ema=>{
            let (f,s)=if rules.strategy==Strategy::Sma {(sma(&prices,rules.fast),sma(&prices,rules.slow))}
                else {(ema(&prices,rules.fast),ema(&prices,rules.slow))};
            f.iter().zip(&s).map(|(a,b)|match (*a,*b) {(Some(a),Some(b)) if a>b=>Signal::Enter,(Some(_),Some(_))=>Signal::Exit,_=>Signal::Hold}).collect()
        }
        Strategy::Rsi=>rsi(&prices,14).iter().map(|x|match x {
            Some(v) if *v<=rules.fast as f64=>Signal::Enter,
            Some(v) if *v>=rules.slow as f64=>Signal::Exit,
            _=>Signal::Hold
        }).collect(),
        Strategy::Breakout=>bars.iter().enumerate().map(|(i,b)|{
            if i<rules.slow {return Signal::Hold;}
            let high=bars[i-rules.slow..i].iter().map(|x|x.high).fold(f64::NEG_INFINITY,f64::max);
            let low=bars[i-rules.fast..i].iter().map(|x|x.low).fold(f64::INFINITY,f64::min);
            if b.close>high {Signal::Enter} else if b.close<low {Signal::Exit} else {Signal::Hold}
        }).collect(),
    }
}
pub fn latest_signal(candles:&[Candle],rules:&Rules)->Signal {
    let bars:Vec<_>=candles[candles.len().saturating_sub(10_000)..].iter().filter(|c|c.closed).collect();
    if rules.validate().is_err() || bars.len()<rules.warmup() {return Signal::Hold;}
    signals(&bars,rules).last().copied().unwrap_or(Signal::Hold)
}
#[derive(Clone,Debug,Deserialize)]
pub struct Assumptions {
    pub capital:f64, pub fee_bps:f64, pub slippage_bps:f64,
}
impl Assumptions {
    fn validate(&self)->Result<(),String>{
        if !(1.0..=1_000_000.0).contains(&self.capital) || !(0.0..=100.0).contains(&self.fee_bps) || !(0.0..=100.0).contains(&self.slippage_bps) {return Err("Invalid capital or fee/slippage assumption".into());}
        Ok(())
    }
}
fn closed(candles:&[Candle])->Result<Vec<&Candle>,String>{
    let bars:Vec<_>=candles.iter().filter(|c|c.closed).collect();
    if bars.windows(2).any(|w|w[0].time>=w[1].time) || bars.iter().any(|c|![c.open,c.high,c.low,c.close].iter().all(|v|v.is_finite()&&*v>0.0)) {return Err("Invalid historical sequence".into());}
    Ok(bars)
}
fn replay(bars:&[&Candle],rules:&Rules,a:&Assumptions,start:usize)->Result<Report,String>{
    rules.validate()?;a.validate()?;
    let start=start.max(rules.warmup());
    if bars.len()<=start+1 {return Err("Not enough closed candles".into());}
    let sig=signals(bars,rules);
    let fee=a.fee_bps/10000.0;let slip=a.slippage_bps/10000.0;
    let mut cash=a.capital;let mut qty=0.0;let mut basis=0.0;let mut fees=0.0;
    let mut peak=a.capital;let mut drawdown=0.0_f64;let mut completed=0;let mut wins=0;
    let hold=a.capital/(bars[start].open*(1.0+slip)*(1.0+fee));
    let mut curve=Vec::new();let mut fills=Vec::new();
    for i in start..bars.len(){
        let previous=bars[i-1].close;
        let pnl_pct=if qty>0.0 {(qty*previous/basis-1.0)*100.0}else{0.0};
        let protective_exit=qty>0.0 && ((rules.stop_loss_pct>0.0 && pnl_pct<=-rules.stop_loss_pct)||(rules.take_profit_pct>0.0 && pnl_pct>=rules.take_profit_pct));
        if sig[i-1]==Signal::Enter && qty==0.0 {
            let price=bars[i].open*(1.0+slip);
            basis=cash*rules.allocation_pct/100.0;
            qty=basis/(price*(1.0+fee));
            let f=qty*price*fee;fees+=f;cash-=basis;
            fills.push(ResearchFill{time:bars[i].time,side:"buy",price,quantity:qty,fee:f,pnl:0.0});
        }else if qty>0.0&&(sig[i-1]==Signal::Exit||protective_exit){
            let price=bars[i].open*(1.0-slip);let gross=qty*price;let f=gross*fee;
            fees+=f;let net=gross-f;let pnl=net-basis;cash+=net;completed+=1;if pnl>0.0{wins+=1;}
            fills.push(ResearchFill{time:bars[i].time,side:"sell",price,quantity:qty,fee:f,pnl});
            qty=0.0;basis=0.0;
        }
        let equity=cash+qty*bars[i].close;
        peak=peak.max(equity);drawdown=drawdown.max((peak-equity)/peak);
        curve.push(Point{time:bars[i].time,equity,benchmark:hold*bars[i].close});
    }
    let last=curve.last().unwrap();
    Ok(Report{bars:curve.len(),final_equity:last.equity,net_return_pct:(last.equity/a.capital-1.0)*100.0,benchmark_pct:(last.benchmark/a.capital-1.0)*100.0,max_drawdown_pct:drawdown*100.0,fees,trades:fills.len(),completed_trades:completed,win_rate_pct:if completed==0{0.0}else{wins as f64/completed as f64*100.0},curve,fills})
}
pub fn run_backtest(candles:&[Candle],rules:&Rules,a:&Assumptions)->Result<Report,String>{
    replay(&closed(candles)?,rules,a,0)
}
#[derive(Debug,Serialize)]
pub struct Trial { pub fast:usize,pub slow:usize,pub train_return_pct:f64,pub train_drawdown_pct:f64 }
#[derive(Debug,Serialize)]
pub struct Optimization { pub trials:Vec<Trial>,pub selected:Rules,pub holdout:Report,pub train_bars:usize,pub holdout_bars:usize }
pub fn optimize(candles:&[Candle],rules:&Rules,a:&Assumptions)->Result<Optimization,String>{
    rules.validate()?;a.validate()?;
    let bars=closed(candles)?;
    let split=bars.len()*7/10;
    if split<60 || bars.len()-split<20 {return Err("Need at least 86 closed candles for a train/holdout split".into());}
    // Fixed, bounded candidate grid. All trials use only the training prefix.
    let pairs:Vec<(usize,usize)>=if rules.strategy==Strategy::Rsi {vec![(20,70),(25,75),(30,70),(35,65),(40,60)]}
        else {vec![(5,20),(5,30),(10,30),(10,50),(15,50),(20,60),(20,100),(30,100)]};
    let common_start=pairs.iter().map(|(fast,slow)|{let mut r=rules.clone();r.fast=*fast;r.slow=*slow;r.warmup()})
        .filter(|warmup|warmup+2<split).max().ok_or("No valid parameter trials")?;
    let mut trials=Vec::new();let mut best:Option<(f64,Rules)>=None;
    for (fast,slow) in pairs {
        let mut candidate=rules.clone();candidate.fast=fast;candidate.slow=slow;
        if candidate.warmup()+2>=split{continue;}
        let report=replay(&bars[..split],&candidate,a,common_start)?;
        let score=report.net_return_pct-report.max_drawdown_pct;
        trials.push(Trial{fast,slow,train_return_pct:report.net_return_pct,train_drawdown_pct:report.max_drawdown_pct});
        if best.as_ref().map_or(true,|(old,_)|score>*old){best=Some((score,candidate));}
    }
    let selected=best.ok_or("No valid parameter trials")?.1;
    // Holdout begins with fresh virtual capital, but the preceding training candles warm up the indicators.
    let holdout=replay(&bars,&selected,a,split)?;
    Ok(Optimization{trials,selected,holdout,train_bars:split,holdout_bars:bars.len()-split})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bars(n:usize)->Vec<Candle>{(0..n).map(|i| Candle{time:i as u64,open:100.+i as f64,high:101.+i as f64,low:99.+i as f64,close:100.+i as f64,volume:1.,closed:true}).collect()}
    fn rules()->Rules{Rules{strategy:Strategy::Sma,fast:5,slow:10,allocation_pct:100.0,stop_loss_pct:0.0,take_profit_pct:0.0}}
    fn assumptions()->Assumptions{Assumptions{capital:1000.,fee_bps:10.,slippage_bps:5.}}
    #[test] fn rolling_average(){assert_eq!(sma(&[1.,2.,3.,4.],2),vec![None,Some(1.5),Some(2.5),Some(3.5)]);assert_eq!(ema(&[1.,2.,3.,4.],2),vec![None,Some(1.5),Some(2.5),Some(3.5)]);}
    #[test] fn excludes_open_bar_and_requires_history(){
        let mut b=bars(50);let r=run_backtest(&b,&rules(),&assumptions()).unwrap();
        b.push(Candle{time:50,open:100.,high:10000.,low:100.,close:10000.,volume:1.,closed:false});
        let next=run_backtest(&b,&rules(),&assumptions()).unwrap();
        assert_eq!(r.final_equity,next.final_equity);assert_eq!(r.trades,1);
        let mut bad=rules();bad.slow=100;assert!(run_backtest(&b,&bad,&assumptions()).is_err());
    }
    #[test] fn optimizer_does_not_select_on_holdout(){
        let mut b=bars(300);
        let first=optimize(&b,&rules(),&assumptions()).unwrap();
        for c in &mut b[210..]{c.open*=2.0;c.close*=2.0;c.high*=2.0;c.low*=2.0;}
        let second=optimize(&b,&rules(),&assumptions()).unwrap();
        assert_eq!((first.selected.fast,first.selected.slow),(second.selected.fast,second.selected.slow));
        assert_eq!(first.holdout_bars,90);
    }
}
