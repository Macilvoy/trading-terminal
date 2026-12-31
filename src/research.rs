//! Educational SMA crossover replay using closed candles and next-open execution.
use crate::market::Candle;
use serde::Serialize;
#[derive(Debug, Serialize)]
pub struct Point { pub time:u64, pub equity:f64, pub benchmark:f64 }
#[derive(Debug, Serialize)]
pub struct Report {
    pub bars:usize, pub final_equity:f64, pub net_return_pct:f64, pub benchmark_pct:f64,
    pub max_drawdown_pct:f64, pub fees:f64, pub trades:usize, pub completed_trades:usize,
    pub win_rate_pct:f64, pub curve:Vec<Point>,
}
pub fn sma(values:&[f64], period:usize)->Vec<Option<f64>> {
    let mut sum=0.0;
    values.iter().enumerate().map(|(i,&x)| {
        sum+=x;
        if i>=period { sum-=values[i-period]; }
        (period>0 && i+1>=period).then(||sum/period as f64)
    }).collect()
}
pub fn backtest(candles:&[Candle], fast:usize, slow:usize, capital:f64, fee_bps:f64, slippage_bps:f64)->Result<Report,String> {
    if fast<2 || slow<=fast || slow>200 { return Err("Require 2 ≤ fast < slow ≤ 200".into()); }
    if !capital.is_finite() || !(1.0..=1_000_000.0).contains(&capital) || !fee_bps.is_finite() ||
        !(0.0..=100.0).contains(&fee_bps) || !slippage_bps.is_finite() || !(0.0..=100.0).contains(&slippage_bps) {
        return Err("Invalid capital, fee or slippage assumption".into());
    }
    let bars:Vec<_>=candles.iter().filter(|c|c.closed).collect();
    if bars.len()<=slow+1 { return Err("Not enough closed candles".into()); }
    if bars.windows(2).any(|w| w[0].time>=w[1].time) || bars.iter().any(|c|!c.open.is_finite() || !c.close.is_finite() || c.open<=0.0 || c.close<=0.0) {
        return Err("Invalid historical sequence".into());
    }
    let prices:Vec<_>=bars.iter().map(|c|c.close).collect();
    let f=sma(&prices,fast); let s=sma(&prices,slow);
    let fee=fee_bps/10000.0; let slip=slippage_bps/10000.0;
    let mut cash=capital; let mut qty=0.0; let mut basis=0.0; let mut fees=0.0;
    let mut peak=capital; let mut drawdown=0.0_f64; let mut count=0; let mut completed=0; let mut wins=0;
    // Benchmark enters at the first evaluation bar's open with identical assumptions.
    let hold=capital/(bars[slow].open*(1.0+slip)*(1.0+fee));
    let mut curve=Vec::new();
    for i in slow..bars.len() {
        let (a,b)=(f[i-1].unwrap(),s[i-1].unwrap());
        if a>b && qty==0.0 {
            let price=bars[i].open*(1.0+slip);
            qty=cash/(price*(1.0+fee)); basis=cash;
            fees+=qty*price*fee; cash=0.0; count+=1;
        } else if a<=b && qty>0.0 {
            let gross=qty*bars[i].open*(1.0-slip);
            fees+=gross*fee; cash=gross*(1.0-fee); qty=0.0; count+=1; completed+=1;
            if cash>basis { wins+=1; }
        }
        let equity=cash+qty*bars[i].close;
        peak=peak.max(equity); drawdown=drawdown.max((peak-equity)/peak);
        curve.push(Point {time:bars[i].time,equity,benchmark:hold*bars[i].close});
    }
    let last=curve.last().unwrap();
    Ok(Report { bars:curve.len(), final_equity:last.equity, net_return_pct:(last.equity/capital-1.0)*100.0,
        benchmark_pct:(last.benchmark/capital-1.0)*100.0, max_drawdown_pct:drawdown*100.0, fees,
        trades:count, completed_trades:completed, win_rate_pct:if completed==0 {0.0} else {wins as f64/completed as f64*100.0},curve })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn rolling_average() { assert_eq!(sma(&[1.,2.,3.,4.],2),vec![None,Some(1.5),Some(2.5),Some(3.5)]); }
    #[test] fn excludes_open_bar_and_requires_history() {
        let mut bars:Vec<_>=(0..50).map(|i| Candle{time:i,open:100.+i as f64,high:101.+i as f64,low:99.+i as f64,close:100.+i as f64,volume:1.,closed:true}).collect();
        let r=backtest(&bars,5,10,1000.,10.,5.).unwrap();
        bars.push(Candle{time:50,open:100.,high:10000.,low:100.,close:10000.,volume:1.,closed:false});
        let next=backtest(&bars,5,10,1000.,10.,5.).unwrap();
        assert_eq!(r.final_equity,next.final_equity);
        assert_eq!(r.trades,1);
        assert!(backtest(&bars,10,100,1000.,10.,5.).is_err());
    }
}
