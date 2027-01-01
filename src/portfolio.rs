//! Local, bounded equity observations; independent of the trade ledger and feed tasks.
use crate::market::{Source,Shared,now_ms};
use rust_decimal::Decimal;
use serde::{Deserialize,Serialize};
use std::{fs::{self,File,OpenOptions},io::{Read,Write},path::{Path,PathBuf},sync::{Arc,Mutex},time::{Duration,Instant}};
use tokio::sync::oneshot;

const SAMPLE_MS:u64=10_000;
const COARSE_MS:u64=300_000;
const RECENT_MS:u64=2*60*60*1000;
const RETENTION_MS:u64=30*24*60*60*1000;
const MAX_POINTS:usize=9_400;
const MAX_BYTES:u64=8*1024*1024;
const CHART_POINTS:usize=1_600;

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Point {
    pub time:u64,
    pub equity:Decimal,
    pub cash:Decimal,
    pub realized:Decimal,
    pub fees:Decimal,
    pub positions:usize,
    pub live_positions:usize,
    pub gap_before:bool,
    pub interval_ms:u64,
}
impl Point {
    pub fn complete(&self)->bool {self.live_positions==self.positions}
    fn valid(&self)->bool {
        self.time>0 && self.equity>=Decimal::ZERO && self.cash>=Decimal::ZERO &&
            self.fees>=Decimal::ZERO && self.live_positions<=self.positions &&
            matches!(self.interval_ms,SAMPLE_MS|COARSE_MS)
    }
    pub fn new(time:u64,equity:Decimal,cash:Decimal,realized:Decimal,fees:Decimal,positions:usize,live_positions:usize)->Self {
        Self{time,equity,cash,realized,fees,positions,live_positions,gap_before:true,interval_ms:SAMPLE_MS}
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Deserialize,Serialize)]
pub enum Range {
    #[serde(rename="1h")] Hour,
    #[serde(rename="24h")] Day,
    #[serde(rename="7d")] Week,
    #[serde(rename="30d")] Month,
}
impl Range {
    fn ms(self)->u64 {
        match self {Self::Hour=>3_600_000,Self::Day=>86_400_000,Self::Week=>7*86_400_000,Self::Month=>RETENTION_MS}
    }
}
#[derive(Serialize,Deserialize)]
struct FileData {version:u32,source:Source,points:Vec<Point>}
#[derive(Default)]
struct History {
    points:Vec<Point>,
    dirty:bool,
    blocked:bool,
    error:Option<String>,
    saved_at:Option<u64>,
}
impl History {
    fn record(&mut self,mut p:Point,segment_start:bool)->bool {
        if let Some(old)=self.points.last(){
            if p.time<=old.time || p.time/SAMPLE_MS==old.time/SAMPLE_MS {return false;}
            p.gap_before=segment_start||p.time.saturating_sub(old.time)>3*SAMPLE_MS || !old.complete() || !p.complete();
        }
        let now=p.time;
        self.points.push(p);
        self.compact(now);
        self.dirty=true;
        true
    }
    // Preserve actual observation timestamps, not fabricated bucket timestamps.
    // A bucket retains its last observation and carries forward any gap marker.
    fn compact(&mut self,now:u64) {
        let oldest=now.saturating_sub(RETENTION_MS);
        let recent=now.saturating_sub(RECENT_MS);
        let mut out:Vec<Point>=Vec::with_capacity(self.points.len());
        for mut p in self.points.drain(..).filter(|p|p.time>=oldest) {
            if p.time<recent {
                p.interval_ms=COARSE_MS;
                if let Some(prior)=out.last_mut() {
                    if prior.interval_ms==COARSE_MS && prior.time/COARSE_MS==p.time/COARSE_MS {
                        p.gap_before|=prior.gap_before||!prior.complete();
                        *prior=p;continue;
                    }
                }
            }
            out.push(p);
        }
        if out.len()>MAX_POINTS {out.drain(..out.len()-MAX_POINTS);}
        if let Some(first)=out.first_mut(){first.gap_before=true;}
        self.points=out;
    }
    fn view(&self,source:Source,range:Range,now:u64,full:bool)->View {
        let cutoff=now.saturating_sub(range.ms());
        let samples:Vec<_>=self.points.iter().filter(|p|p.time>=cutoff&&p.time<=now).collect();
        let mut first=None;let mut last=None;let mut peak=Decimal::ZERO;let mut drawdown=Decimal::ZERO;let mut complete=0;
        for p in &samples {
            if !p.complete(){continue;}
            if first.is_none(){first=Some(*p);}
            last=Some(*p);complete+=1;peak=peak.max(p.equity);
            if peak>Decimal::ZERO {drawdown=drawdown.max((peak-p.equity)/peak*Decimal::from(100));}
        }
        let period_return_pct=match (first,last) {
            (Some(a),Some(b)) if complete>=2&&a.equity>Decimal::ZERO=>b.equity.checked_sub(a.equity)
                .and_then(|v|v.checked_div(a.equity))
                .and_then(|v|v.checked_mul(Decimal::from(100)))
                .map(|v|v.round_dp(6)),
            _=>None
        };
        let mut points=Vec::new();
        if full || samples.len()<=CHART_POINTS{
            points.extend(samples.iter().map(|p|(**p).clone()));
        } else {
            // Group retained observations in order, not by invented timestamps.
            // Preserve discontinuities between the chart representatives.
            let chunk=samples.len().div_ceil(CHART_POINTS);
            for group in samples.chunks(chunk) {
                let mut p=(**group.last().unwrap()).clone();
                p.gap_before|=group.iter().any(|v|v.gap_before||!v.complete());
                points.push(p);
            }
        }
        if let Some(first)=points.first_mut(){first.gap_before=true;}
        View{source,range,initial_cash:Decimal::from(crate::paper::INITIAL_CASH),samples:samples.len(),complete_samples:complete,
            first_complete_ms:first.map(|p|p.time),last_complete_ms:last.map(|p|p.time),latest:samples.last().map(|p|(**p).clone()),
            period_return_pct,max_drawdown_pct:(complete>=2).then_some(drawdown.round_dp(6)),points,saved_at:self.saved_at,error:self.error.clone()}
    }
}
#[derive(Serialize)]
pub struct View {
    pub source:Source,pub range:Range,pub initial_cash:Decimal,
    pub samples:usize,pub complete_samples:usize,pub first_complete_ms:Option<u64>,pub last_complete_ms:Option<u64>,
    pub latest:Option<Point>,pub period_return_pct:Option<Decimal>,pub max_drawdown_pct:Option<Decimal>,
    pub points:Vec<Point>,pub saved_at:Option<u64>,pub error:Option<String>,
}

fn path(dir:&Path,source:Source)->PathBuf {
    dir.join(match source {Source::Demo=>"demo-equity-v1.json",Source::Binance=>"binance-equity-v1.json"})
}
fn load(dir:&Path,source:Source)->History {
    let file=path(dir,source);
    let result=(||->Result<History,String>{
        let f=match File::open(&file){
            Ok(f)=>f,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(History::default()),Err(e)=>return Err(e.to_string())
        };
        let mut bytes=Vec::new();
        f.take(MAX_BYTES+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        if bytes.len() as u64>MAX_BYTES{return Err("Equity history size bound exceeded".into());}
        let data:FileData=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
        if data.version!=1||data.source!=source||data.points.len()>MAX_POINTS||
            data.points.iter().any(|p|!p.valid())||data.points.windows(2).any(|w|w[0].time>=w[1].time) {
            return Err("Invalid equity history format or source".into());
        }
        let saved_at=data.points.last().map(|p|p.time);
        let mut h=History{points:data.points,saved_at,..Default::default()};
        h.compact(now_ms());
        Ok(h)
    })();
    result.unwrap_or_else(|e|History{blocked:true,error:Some(format!("Equity history not overwritten: {e}. Repair or move the history file and restart.")),..Default::default()})
}
fn save(dir:&Path,source:Source,points:Vec<Point>)->Result<(),String>{
    let file=path(dir,source);let temp=file.with_extension("tmp");
    let result=(||->Result<(),String>{
        let bytes=serde_json::to_vec(&FileData{version:1,source,points}).map_err(|e|e.to_string())?;
        if bytes.len() as u64>MAX_BYTES{return Err("Equity history size bound exceeded".into());}
        let mut f=OpenOptions::new().create(true).truncate(true).write(true).open(&temp).map_err(|e|e.to_string())?;
        f.write_all(&bytes).and_then(|_|f.sync_all()).map_err(|e|e.to_string())?;
        drop(f);
        fs::rename(&temp,&file).map_err(|e|e.to_string())?;
        Ok(())
    })();
    if result.is_err(){let _=fs::remove_file(&temp);}
    result
}
struct Histories{demo:History,binance:History}
impl Histories {
    fn get(&self,source:Source)->&History{match source{Source::Demo=>&self.demo,Source::Binance=>&self.binance}}
    fn get_mut(&mut self,source:Source)->&mut History{match source{Source::Demo=>&mut self.demo,Source::Binance=>&mut self.binance}}
}
#[derive(Clone)]
pub struct Tracker{inner:Arc<Mutex<Histories>>,dir:PathBuf}
impl Tracker {
    pub fn open(dir:&Path)->Self{
        Self{inner:Arc::new(Mutex::new(Histories{demo:load(dir,Source::Demo),binance:load(dir,Source::Binance)})),dir:dir.to_owned()}
    }
    pub fn view(&self,source:Source,range:Range,full:bool)->View{
        self.inner.lock().expect("portfolio lock").get(source).view(source,range,now_ms(),full)
    }
    fn capture(&self,engine:&Shared,last_source:&mut Option<Source>){
        // The engine lock holds only a consistent lightweight account sample;
        // history compaction and persistence never hold the feed/execution lock.
        let (source,point)={
            let e=engine.lock().expect("engine lock");
            let source=e.market.selection.source;
            let point=e.account(source).equity_point(now_ms(),|symbol|e.feeds().any(|m|m.selection.source==source&&m.selection.symbol==symbol&&m.fresh()));
            (source,point)
        };
        let recorded=self.inner.lock().expect("portfolio lock").get_mut(source).record(point,*last_source!=Some(source));
        if recorded{*last_source=Some(source);}
    }
    async fn checkpoint(&self){
        for source in [Source::Demo,Source::Binance] {
            let points={
                let histories=self.inner.lock().expect("portfolio lock");let h=histories.get(source);
                if h.blocked||!h.dirty{continue;}h.points.clone()
            };
            let latest=points.last().map(|p|p.time);
            let dir=self.dir.clone();
            let result=tokio::task::spawn_blocking(move||save(&dir,source,points)).await.map_err(|e|e.to_string()).and_then(|r|r);
            let mut histories=self.inner.lock().expect("portfolio lock");let h=histories.get_mut(source);
            match result {
                Ok(())=>{h.dirty=false;h.error=None;h.saved_at=latest;},
                Err(e)=>{h.error=Some(format!("Equity checkpoint failed (will retry): {e}"));}
            }
        }
    }
    pub fn start(&self,engine:Shared)->(oneshot::Sender<()>,tokio::task::JoinHandle<()>){
        let (stop,mut stopping)=oneshot::channel();
        let tracker=self.clone();
        let task=tokio::spawn(async move {
            let mut interval=tokio::time::interval(Duration::from_millis(SAMPLE_MS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last_checkpoint=None;
            let mut last_source=None;
            loop {
                tokio::select! {
                    _=&mut stopping=>break,
                    _=interval.tick()=>{
                        tracker.capture(&engine,&mut last_source);
                        if last_checkpoint.is_none_or(|t:Instant|t.elapsed()>=Duration::from_secs(30)){
                            last_checkpoint=Some(Instant::now());
                            tracker.checkpoint().await;
                        }
                    }
                }
            }
            tracker.checkpoint().await;
        });
        (stop,task)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn p(t:u64,e:i64,complete:bool)->Point {
        Point::new(t,Decimal::from(e),Decimal::from(100),Decimal::ZERO,Decimal::ZERO,1,if complete{1}else{0})
    }
    #[test]
    fn observed_returns_and_drawdown_skip_incomplete_and_preserve_gaps(){
        let mut h=History::default();let t=100_000_000;
        for (offset,e,complete) in [(0,100,true),(10_000,120,true),(20_000,20,false),(30_000,90,true),(90_000,110,true)]{
            assert!(h.record(p(t+offset,e,complete),false));
        }
        assert!(!h.record(p(t+90_001,100,true),false));
        assert!(!h.record(p(t+10_000,100,true),false));
        let v=h.view(Source::Demo,Range::Hour,t+90_000,false);
        assert_eq!(v.samples,5);assert_eq!(v.complete_samples,4);
        assert_eq!(v.period_return_pct,Some(Decimal::from(10)));
        assert_eq!(v.max_drawdown_pct,Some(Decimal::from(25)));
        assert!(v.points[2].gap_before&&v.points[3].gap_before&&v.points[4].gap_before);
        assert!(!v.points[1].gap_before);
        let only=h.view(Source::Demo,Range::Hour,t+90_000+3_600_000,false);
        assert_eq!(only.samples,1);assert!(only.period_return_pct.is_none()&&only.max_drawdown_pct.is_none());
    }
    #[test]
    fn extreme_retained_values_do_not_panic_or_invent_a_return(){
        let t=100_000;
        let mut h=History::default();
        let mut tiny=p(t,1,true);tiny.equity=Decimal::new(1,28);tiny.cash=Decimal::ZERO;
        let mut huge=p(t+SAMPLE_MS,1,true);huge.equity=Decimal::MAX;
        h.record(tiny,false);h.record(huge,false);
        assert!(h.view(Source::Demo,Range::Hour,t+SAMPLE_MS,false).period_return_pct.is_none());
    }
    #[test]
    fn compaction_is_bounded_and_chart_view_preserves_breaks(){
        let now=RETENTION_MS*2;
        let mut h=History::default();
        // Bulk deterministic fixture; compaction retains actual timestamps.
        h.points=(0..=RETENTION_MS/SAMPLE_MS+100).map(|i|{
            let t=now-RETENTION_MS-100*SAMPLE_MS+i*SAMPLE_MS;
            let mut p=p(t,100,true);p.gap_before=(t%COARSE_MS)==0;p
        }).collect();
        h.compact(now);
        assert!(h.points.len()<=MAX_POINTS);
        assert!(h.points[0].time>=now-RETENTION_MS);
        assert!(h.points.iter().filter(|p|p.interval_ms==SAMPLE_MS).count()<=RECENT_MS as usize/SAMPLE_MS as usize+1);
        assert_eq!(h.points.last().unwrap().time,now);
        assert!(h.points.windows(2).all(|w|w[0].time<w[1].time));
        let v=h.view(Source::Binance,Range::Month,now,false);
        assert!(v.points.len()<=CHART_POINTS&&v.points.iter().any(|p|p.gap_before));
        assert_eq!(v.samples,h.points.len());
        assert_eq!(h.view(Source::Binance,Range::Month,now,true).points.len(),h.points.len());
    }
    #[tokio::test]
    async fn checkpoint_collects_only_active_account_and_marks_background_coverage(){
        use crate::{Engine,instrument::InstrumentRules,market::{Book,Level,Market,Selection},paper::{Account,Side}};
        let dir=std::env::temp_dir().join(format!("terminal-equity-active-{}-{}",std::process::id(),now_ms()));
        fs::create_dir_all(&dir).unwrap();
        let one=Decimal::ONE;let d=|n:i64|Decimal::from(n);
        let book=Book{bids:vec![Level{price:d(99),quantity:d(10)}],asks:vec![Level{price:d(101),quantity:d(10)}]};
        let mut account=Account::default();
        for symbol in ["BTCUSDT","ETHUSDT"]{account.execute(symbol,Side::Buy,one,&book,(1,1),&InstrumentRules::demo()).unwrap();}
        let expected=account.view().equity;
        let selection=Selection{source:Source::Demo,..Default::default()};
        let mut engine=Engine::new(selection.clone(),account,Account::default());
        let mut background=Market::new(Selection{symbol:"ETHUSDT".into(),..selection},8);
        background.book=book;background.status="ready";background.last_book=Some(Instant::now());
        engine.background.insert("ETHUSDT".into(),background);
        let shared=Arc::new(Mutex::new(engine));
        let tracker=Tracker::open(&dir);let mut last_source=None;
        tracker.capture(&shared,&mut last_source);tracker.checkpoint().await;
        let demo=tracker.view(Source::Demo,Range::Hour,true);
        let point=demo.latest.unwrap();
        assert_eq!(point.equity,expected);assert_eq!(point.positions,2);assert_eq!(point.live_positions,1);
        assert!(demo.saved_at.is_some()&&demo.complete_samples==0);
        assert!(!path(&dir,Source::Binance).exists());
        {
            let mut e=shared.lock().unwrap();
            e.market=Market::new(Selection::default(),9);e.background.clear();
        }
        tracker.capture(&shared,&mut last_source);tracker.checkpoint().await;
        let restored=Tracker::open(&dir);
        assert_eq!(restored.view(Source::Demo,Range::Hour,true).latest.unwrap().equity,expected);
        let binance=restored.view(Source::Binance,Range::Hour,true);
        assert_eq!(binance.latest.unwrap().equity,d(crate::paper::INITIAL_CASH));
        assert_eq!(binance.complete_samples,1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn persistent_sources_are_isolated_and_corruption_is_not_overwritten(){
        let dir=std::env::temp_dir().join(format!("terminal-equity-{}-{}",std::process::id(),now_ms()));
        fs::create_dir_all(&dir).unwrap();
        let point=p(now_ms(),100,true);
        save(&dir,Source::Demo,vec![point]).unwrap();
        assert_eq!(load(&dir,Source::Demo).points.len(),1);
        assert!(load(&dir,Source::Binance).points.is_empty());
        fs::write(path(&dir,Source::Binance),"broken").unwrap();
        let h=load(&dir,Source::Binance);
        assert!(h.blocked&&h.error.is_some());
        let raw=fs::read_to_string(path(&dir,Source::Binance)).unwrap();
        assert_eq!(raw,"broken");
        fs::remove_dir_all(dir).unwrap();
    }
}
