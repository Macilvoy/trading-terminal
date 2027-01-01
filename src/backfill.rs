//! On-demand and bounded automatic public candle backfill. Never runs in the feed loop.
use crate::{history::{self,HistoryCache},market::{self,Candle,Market,Selection,Shared,Source,interval_ms,now_ms}};
use serde::Serialize;
use serde_json::Value;
use std::{sync::Arc,time::Duration};
use tokio::time::sleep;

const PAGE:usize=1000;
const MANUAL_PAGES:usize=50;
const AUTO_PAGES:usize=10;
const REST:&str="https://data-api.binance.vision";

#[derive(Clone,Debug,Serialize)]
pub struct Progress{
    pub phase:&'static str,
    pub automatic:bool,
    pub target:usize,
    pub pages:usize,
    pub received:usize,
    pub message:String,
}
impl Default for Progress{
    fn default()->Self{Self{phase:"idle",automatic:false,target:0,pages:0,received:0,message:"Download older public candles on demand.".into()}}
}
impl Progress{
    pub fn active(&self)->bool{matches!(self.phase,"queued"|"running")}
}
pub fn queue(m:&mut Market,target:usize,automatic:bool)->Result<(),String>{
    if m.selection.source!=Source::Binance{return Err("Historical downloads require Binance public mode".into());}
    if m.archive.is_empty(){return Err("Wait for the initial public candle history".into());}
    if !automatic && ![10_000,25_000,history::MAX_HISTORY].contains(&target){return Err("Choose 10,000, 25,000 or 50,000 candles".into());}
    if m.history_job.active(){return Err("A history download is already running; cancel it first".into());}
    m.history_job_id+=1;
    m.auto_repaired_seed=m.history_seed;
    m.history_job=Progress{phase:"queued",automatic,target,pages:0,received:0,
        message:if automatic{"Queued repair of missing cached candles".into()}else{"Queued public history download".into()}};
    Ok(())
}
pub fn cancel(m:&mut Market)->bool{
    if !m.history_job.active(){return false;}
    m.history_job.phase="cancelled";m.history_job.message="Cancelled; completed pages remain cached".into();true
}
#[derive(Clone)]
struct Job{generation:u64,id:u64,selection:Selection,automatic:bool}
impl Job{
    fn current(&self,m:&Market)->bool{
        m.generation==self.generation&&m.history_job_id==self.id&&m.history_job.active()
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct Plan{start:u64,end:u64,count:usize}
fn plan(m:&Market)->Option<Plan>{
    let dt=interval_ms(&m.selection.interval);
    let first=m.archive.get(m.archive_start)?.time;
    let mut count=if m.history_job.automatic{
        if m.archive_start==0{return None;}PAGE
    }else{PAGE.min(m.history_job.target.saturating_sub(m.research_bars))};
    // Repair the gap immediately preceding the usable run before extending
    // into older range. Request only missing open-time slots in that gap.
    if m.archive_start>0{
        let prior=m.archive[m.archive_start-1].time;
        let gap=first.saturating_sub(prior)/dt;
        count=count.min(gap.saturating_sub(1) as usize);
    }
    count=count.min((first/dt) as usize);
    if count==0{return None;}
    Some(Plan{start:first-dt*count as u64,end:first-1,count})
}
fn parse_page(rows:Vec<Value>,p:Plan,dt:u64,now:u64)->Result<Vec<Candle>,String>{
    if rows.len()>p.count{return Err("Historical response exceeds requested page".into());}
    let mut bars=Vec::with_capacity(rows.len());
    for row in rows{
        let c=market::rest_candle(&row,now).ok_or("Invalid historical candle")?;
        let close=c.time.checked_add(dt).and_then(|t|t.checked_sub(1)).ok_or("Historical candle timestamp overflow")?;
        if !c.closed||c.time%dt!=0||c.time<p.start||c.time>p.end||close>p.end||row.get(6).and_then(Value::as_u64)!=Some(close)
            || bars.last().is_some_and(|last:&Candle|last.time>=c.time) {
            return Err("Historical page is not ordered, closed and within the requested UTC range".into());
        }
        bars.push(c);
    }
    Ok(bars)
}
async fn fetch(shared:&Shared,client:&reqwest::Client,rest:&str,sel:&Selection,p:Plan)->Result<Vec<Candle>,String>{
    market::wait_public_rest(shared).await;
    let (start,end,count)=(p.start.to_string(),p.end.to_string(),p.count.to_string());
    let response=client.get(format!("{rest}/api/v3/klines")).query(&[
        ("symbol",sel.symbol.as_str()),("interval",sel.interval.as_str()),("startTime",start.as_str()),
        ("endTime",end.as_str()),("limit",count.as_str())]).send().await.map_err(|e|format!("Historical request: {e}"))?;
    if matches!(response.status().as_u16(),418|429){
        let seconds=response.headers().get(reqwest::header::RETRY_AFTER).and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<u64>().ok()).unwrap_or(120).max(60);
        market::public_cooldown(shared,Duration::from_secs(seconds));
        return Err(format!("Exchange rate limited history ({seconds}s cooldown); try again after cooldown"));
    }
    let rows=response.error_for_status().map_err(|e|format!("Historical request: {e}"))?.json::<Vec<Value>>().await.map_err(|e|format!("Historical response: {e}"))?;
    parse_page(rows,p,interval_ms(&sel.interval),now_ms())
}
fn current(shared:&Shared,job:&Job)->bool{job.current(&shared.lock().expect("engine lock").market)}
fn finish(shared:&Shared,job:&Job,phase:&'static str,message:impl Into<String>){
    let mut e=shared.lock().expect("engine lock");let m=&mut e.market;
    if job.current(m){m.history_job.phase=phase;m.history_job.message=message.into();}
}
// Compare immutable snapshots so page publication cannot erase a concurrently
// closed live candle or recent REST correction. Prior archive wins overlap.
async fn publish(shared:&Shared,cache:&HistoryCache,job:&Job,page:Vec<Candle>)->Result<bool,String>{
    let received=page.len();let page=Arc::new(page);
    let dt=interval_ms(&job.selection.interval);
    loop{
        let (prior,first)={
            let e=shared.lock().expect("engine lock");let m=&e.market;
            if !job.current(m){return Ok(false);}
            (m.archive.clone(),m.research_start)
        };
        let (before,new)=(prior.clone(),page.clone());
        let (bars,start)=tokio::task::spawn_blocking(move||{
            let combined=history::merge_bounded(&new,&before,dt,now_ms());
            let start=history::continuous_start(&combined,dt);(Arc::new(combined),start)
        }).await.map_err(|e|format!("Historical merge: {e}"))?;
        // Backfill waits for a cache queue slot outside the engine lock; unlike
        // a feed callback it must not silently drop its accepted checkpoint.
        let permit_request=cache.reserve();
        tokio::pin!(permit_request);
        let permit=loop{
            tokio::select!{
                reserved=&mut permit_request=>break reserved?,
                _=sleep(Duration::from_millis(100))=>if !current(shared,job){return Ok(false);}
            }
        };
        let mut e=shared.lock().expect("engine lock");let m=&mut e.market;
        if !job.current(m){return Ok(false);}
        if !Arc::ptr_eq(&m.archive,&prior){continue;}
        m.install_archive(bars,start);m.history_job.pages+=1;m.history_job.received+=received;
        permit.send((job.selection.clone(),m.archive.clone()));
        return Ok(m.research_start.zip(first).is_some_and(|(new,old)|new<old));
    }
}
async fn run_job(shared:&Shared,cache:&HistoryCache,client:&reqwest::Client,rest:&str,job:Job){
    let pages=if job.automatic{AUTO_PAGES}else{MANUAL_PAGES};
    for index in 0..pages{
        let p={
            let mut e=shared.lock().expect("engine lock");
            let waiting=e.rest_retry_until.is_some_and(|t|t>std::time::Instant::now());
            let m=&mut e.market;
            if !job.current(m){return;}
            m.history_job.phase="running";
            m.history_job.message=if waiting{"Waiting for shared public REST cooldown".into()}else{format!("Downloading page {} · {} continuous candles",index+1,m.research_bars)};
            plan(m)
        };
        let Some(p)=p else {
            finish(shared,&job,"complete",if job.automatic{"Cached gap repaired or no further aligned slots"}else{"Requested history is available (or earliest UTC boundary reached)"});
            return;
        };
        let mut request=Box::pin(fetch(shared,client,rest,&job.selection,p));
        let result=loop{
            tokio::select!{
                res=&mut request=>break res,
                _=sleep(Duration::from_millis(100))=>if !current(shared,&job){return;}
            }
        };
        let page=match result {Ok(v)=>v,Err(e)=>{finish(shared,&job,"error",e);return;}};
        if page.is_empty(){finish(shared,&job,"partial","No earlier candles returned for the requested range; available history retained");return;}
        match publish(shared,cache,&job,page).await{
            Ok(true)=>{},
            Ok(false)=>{
                finish(shared,&job,"partial","A missing candle still separates historical segments; no prices invented");return;
            }
            Err(e)=>{finish(shared,&job,"error",e);return;}
        }
        // At most one request at a time, one per ~750 ms plus round trip.
        if !current(shared,&job){return;}
        sleep(Duration::from_millis(750)).await;
    }
    let done={let e=shared.lock().expect("engine lock");if !job.current(&e.market){return;}plan(&e.market).is_none()};
    finish(shared,&job,if done{"complete"}else{"partial"},if done{"Requested history is available or cached gap repaired"}else{"Request budget reached; completed pages retained. Resume manually to extend history."});
}
pub async fn run(shared:Shared,cache:HistoryCache,client:reqwest::Client){
    loop{
        let job={
            let mut e=shared.lock().expect("engine lock");let m=&mut e.market;
            if m.selection.source==Source::Binance&&!m.history_job.active()&&m.history_seed>m.auto_repaired_seed{
                m.auto_repaired_seed=m.history_seed;
                if m.archive_start>0{let _=queue(m,history::MAX_HISTORY,true);}
            }
            (m.history_job.phase=="queued").then(||Job{generation:m.generation,id:m.history_job_id,selection:m.selection.clone(),automatic:m.history_job.automatic})
        };
        if let Some(job)=job{run_job(&shared,&cache,&client,REST,job).await;}
        else{sleep(Duration::from_millis(250)).await;}
    }
}

#[derive(Debug,Serialize)]
pub struct ArchivePage{
    pub generation:u64,pub selection:Selection,pub bars:Vec<Candle>,
    pub has_older:bool,pub has_newer:bool,pub gap_before:bool,pub gap_after:bool,
}
pub fn page(m:&Market,before:Option<u64>,after:Option<u64>)->Result<ArchivePage,String>{
    if before.is_some()&&after.is_some(){return Err("Specify either before or after, not both".into());}
    let dt=interval_ms(&m.selection.interval);
    // Demo pages use confirmed chart bars only; no fake public archive.
    let demo:Vec<_>=if m.selection.source==Source::Demo{m.candles.iter().copied().filter(|c|c.closed).collect()}else{vec![]};
    let data=if m.selection.source==Source::Demo{&demo[..]}else{&m.archive[..]};
    let (mut start,mut end)=if let Some(after)=after{
        let start=data.partition_point(|b|b.time<=after);
        let end=(start+PAGE).min(data.len());(start,end)
    }else{
        let end=before.map_or(data.len(),|before|data.partition_point(|b|b.time<before));
        (end.saturating_sub(PAGE),end)
    };
    // Never pass disjoint candles to the same chart indicator/replay window.
    if after.is_some(){
        if let Some(i)=data[start..end].windows(2).position(|w|w[0].time.checked_add(dt)!=Some(w[1].time)){end=start+i+1;}
    }else{start+=history::continuous_start(&data[start..end],dt);}
    let bars=data[start..end].to_vec();
    Ok(ArchivePage{generation:m.generation,selection:m.selection.clone(),bars,has_older:start>0,has_newer:end<data.len(),
        gap_before:start>0&&start<data.len()&&data[start-1].time.checked_add(dt)!=Some(data[start].time),
        gap_after:end>0&&end<data.len()&&data[end-1].time.checked_add(dt)!=Some(data[end].time)})
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::paper::Account;
    use axum::{Router,Json,extract::Query,routing::get};
    use serde_json::json;
    fn bar(time:u64)->Candle{Candle{time,open:100.,high:102.,low:99.,close:101.,volume:5.,closed:true}}
    fn row(time:u64,dt:u64)->Value{json!([time,"100","102","99","101","5",time+dt-1])}
    fn market(times:&[u64])->Market{
        let mut m=Market::new(Selection{interval:"1m".into(),..Default::default()},1);
        let bars:Vec<_>=times.iter().copied().map(bar).collect();
        let start=history::continuous_start(&bars,60_000);
        m.install_archive(Arc::new(bars),start);m
    }
    #[test]
    fn bounded_gap_plan_and_archive_paging_never_bridge_missing_bars(){
        let dt=60_000;let mut m=market(&[dt,dt*2,dt*6,dt*7]);
        queue(&mut m,history::MAX_HISTORY,true).unwrap();
        assert_eq!(plan(&m),Some(Plan{start:3*dt,end:6*dt-1,count:3}));
        assert_eq!(m.research_history().len(),2);
        let latest=page(&m,None,None).unwrap();assert_eq!(latest.bars.len(),2);assert!(latest.has_older&&latest.gap_before);
        let older=page(&m,Some(6*dt),None).unwrap();assert_eq!(older.bars.len(),2);assert!(older.gap_after&&older.has_newer);
        let newer=page(&m,None,Some(2*dt)).unwrap();assert_eq!(newer.bars[0].time,6*dt);
        assert!(page(&m,Some(dt),Some(dt)).is_err());
        cancel(&mut m);
        queue(&mut m,10_000,false).unwrap();
        let mut demo=Market::new(Selection{source:Source::Demo,..Default::default()},2);
        assert!(queue(&mut demo,10_000,false).is_err());
    }
    #[test]
    fn pages_validate_closed_aligned_requested_range_and_order(){
        let dt=60_000;let p=Plan{start:dt,end:3*dt-1,count:2};
        assert_eq!(parse_page(vec![row(dt,dt),row(2*dt,dt)],p,dt,4*dt).unwrap().len(),2);
        for bad in [vec![row(0,dt)],vec![row(dt+1,dt)],vec![row(2*dt,dt),row(dt,dt)],vec![row(dt,dt),row(dt,dt)],vec![row(dt,dt+1)]]{
            assert!(parse_page(bad,p,dt,4*dt).is_err());
        }
        assert!(parse_page(vec![row(2*dt,dt)],p,dt,2*dt+10).is_err());
    }
    #[tokio::test]
    async fn local_throttle_sets_shared_cooldown_and_cancel_fences_old_job(){
        let dt=60_000;
        let mut engine=crate::Engine::new(Selection::default(),Account::default(),Account::default());
        engine.market=market(&[dt*5000,dt*5001]);
        queue(&mut engine.market,10_000,false).unwrap();
        let p=plan(&engine.market).unwrap();
        assert_eq!(p.count,PAGE);assert_eq!(p.start,dt*4000);
        let job=Job{generation:1,id:engine.market.history_job_id,selection:engine.market.selection.clone(),automatic:false};
        let shared=Arc::new(std::sync::Mutex::new(engine));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let rest=format!("http://{}",listener.local_addr().unwrap());
        let router=Router::new().route("/api/v3/klines",get(||async{
            (axum::http::StatusCode::TOO_MANY_REQUESTS,[("retry-after","1")],"throttled")
        }));
        let server=tokio::spawn(async move{axum::serve(listener,router).await.unwrap();});
        let message=fetch(&shared,&reqwest::Client::new(),&rest,&job.selection,p).await.unwrap_err();
        assert!(message.contains("60s cooldown"));
        let mut e=shared.lock().unwrap();
        assert!(e.rest_retry_until.unwrap().saturating_duration_since(std::time::Instant::now())>Duration::from_secs(58));
        assert!(cancel(&mut e.market));
        assert!(!job.current(&e.market));
        queue(&mut e.market,25_000,false).unwrap();
        assert!(!job.current(&e.market));
        server.abort();
    }
    #[tokio::test]
    async fn local_http_gap_repair_merges_and_persists_with_generation_fence(){
        let dt=60_000;let mut engine=crate::Engine::new(Selection::default(),Account::default(),Account::default());
        engine.market=market(&[dt,dt*2,dt*6,dt*7]);
        queue(&mut engine.market,history::MAX_HISTORY,true).unwrap();
        let job=Job{generation:1,id:engine.market.history_job_id,selection:engine.market.selection.clone(),automatic:true};
        let shared=Arc::new(std::sync::Mutex::new(engine));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let rest=format!("http://{}",listener.local_addr().unwrap());
        let router=Router::new().route("/api/v3/klines",get(move|Query(q):Query<std::collections::BTreeMap<String,String>>|async move{
            assert_eq!(q["symbol"],"BTCUSDT");assert_eq!(q["interval"],"1m");
            assert_eq!(q["startTime"],(3*dt).to_string());assert_eq!(q["endTime"],(6*dt-1).to_string());assert_eq!(q["limit"],"3");
            Json(vec![row(3*dt,dt),row(4*dt,dt),row(5*dt,dt)])
        }));
        let server=tokio::spawn(async move{axum::serve(listener,router).await.unwrap();});
        let dir=std::env::temp_dir().join(format!("terminal-backfill-{}-{}",std::process::id(),now_ms()));
        let (cache,writer)=HistoryCache::start(&dir);
        run_job(&shared,&cache,&reqwest::Client::new(),&rest,job.clone()).await;
        {
            let mut e=shared.lock().unwrap();
            assert_eq!(e.market.research_bars,7);assert_eq!(e.market.history_job.phase,"complete");
            assert_eq!(e.market.history_job.pages,1);assert_eq!(e.market.history_total,7);
            e.market.generation+=1;
        }
        assert!(!publish(&shared,&cache,&job,vec![bar(0)]).await.unwrap());
        drop(cache);writer.await.unwrap();
        let cached:Vec<Candle>=serde_json::from_slice(&std::fs::read(dir.join("history-v1/BTCUSDT-1m.json")).unwrap()).unwrap();
        assert_eq!(cached.len(),7);
        server.abort();std::fs::remove_dir_all(dir).unwrap();
    }
}
