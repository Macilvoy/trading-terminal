//! Bounded, best-effort public closed-candle cache. No demo candles or account data.
use crate::market::{Candle,Selection,Source,interval_ms,now_ms};
use std::{collections::BTreeMap,fs::{self,File,OpenOptions},io::{Read,Write},path::{Path,PathBuf},sync::Arc};
use tokio::sync::mpsc;

pub const MAX_HISTORY:usize=50_000;
const MAX_FILES:usize=32;
const MAX_BYTES:u64=16*1024*1024;

// Retain valid, ordered closed observations even across holes. Exchange
// corrections win on overlap; the newest bounded segment takes precedence.
pub fn merge_bounded(old:&[Candle],new:&[Candle],dt:u64,now:u64)->Vec<Candle>{
    let mut by_time=BTreeMap::new();
    for c in old.iter().chain(new) {
        if c.closed && c.valid() && c.time%dt==0 && c.time.checked_add(dt).is_some_and(|end|end<=now) {
            by_time.insert(c.time,*c);
        }
    }
    let mut result:Vec<_>=by_time.into_values().rev().take(MAX_HISTORY).collect();
    result.reverse();result
}
pub fn continuous_start(bars:&[Candle],dt:u64)->usize {
    bars.windows(2).rposition(|w|w[0].time.checked_add(dt)!=Some(w[1].time)).map_or(0,|i|i+1)
}

#[derive(Clone)]
pub struct HistoryCache {
    dir:PathBuf,
    tx:mpsc::Sender<(Selection,Arc<Vec<Candle>>)>,
}
impl HistoryCache {
    pub fn start(data_dir:&Path)->(Self,tokio::task::JoinHandle<()>) {
        let dir=data_dir.join("history-v1");
        let (tx,mut rx)=mpsc::channel::<(Selection,Arc<Vec<Candle>>)>(16);
        let writer_dir=dir.clone();
        let writer=tokio::spawn(async move {
            while let Some((selection,bars))=rx.recv().await {
                let mut batch=BTreeMap::new();
                batch.insert((selection.symbol.clone(),selection.interval.clone()),(selection,vec![bars]));
                // Preserve all accepted observations if a market was reselected
                // before an earlier queued download reached disk.
                for _ in 0..15 {
                    let Ok((selection,bars))=rx.try_recv() else{break};
                    batch.entry((selection.symbol.clone(),selection.interval.clone()))
                        .or_insert_with(||(selection,vec![])).1.push(bars);
                }
                let dir=writer_dir.clone();
                let result=tokio::task::spawn_blocking(move||{
                    for (_, (selection,snapshots)) in batch {
                        let dt=interval_ms(&selection.interval);
                        let now=now_ms();
                        let mut merged=Vec::new();
                        for bars in snapshots{merged=merge_bounded(&merged,&bars,dt,now);}
                        if let Err(e)=save(&dir,&selection,&merged){eprintln!("Candle cache: {e}");}
                    }
                }).await;
                if let Err(e)=result {eprintln!("Candle cache worker: {e}");}
            }
        });
        (Self{dir,tx},writer)
    }
    pub async fn load(&self,sel:&Selection)->Vec<Candle>{
        let (dir,sel)=(self.dir.clone(),sel.clone());
        tokio::task::spawn_blocking(move||read(&dir,&sel)).await.unwrap_or_default()
    }
    pub async fn reserve(&self)->Result<mpsc::Permit<'_,(Selection,Arc<Vec<Candle>>)>,String>{
        self.tx.reserve().await.map_err(|_|"Historical cache writer stopped".into())
    }
    pub fn enqueue(&self,sel:&Selection,bars:Arc<Vec<Candle>>){
        if bars.is_empty() || sel.source!=Source::Binance {return;}
        if self.tx.try_send((sel.clone(),bars)).is_err() {
            // The next completed candle or reconnect rewrites the latest segment.
            eprintln!("Candle cache queue busy; skipped checkpoint");
        }
    }
}

fn path(dir:&Path,sel:&Selection)->Option<PathBuf>{
    (sel.source==Source::Binance && sel.valid()).then(||dir.join(format!("{}-{}.json",sel.symbol,sel.interval)))
}
fn read(dir:&Path,sel:&Selection)->Vec<Candle>{
    let Some(path)=path(dir,sel) else{return vec![];};
    let Ok(file)=File::open(path) else{return vec![];};
    let mut bytes=Vec::new();
    if file.take(MAX_BYTES+1).read_to_end(&mut bytes).is_err() || bytes.len() as u64>MAX_BYTES {return vec![];}
    let Ok(bars)=serde_json::from_slice::<Vec<Candle>>(&bytes) else{return vec![];};
    merge_bounded(&[],&bars,interval_ms(&sel.interval),now_ms())
}
fn save(dir:&Path,sel:&Selection,bars:&[Candle])->Result<(),String>{
    let Some(file)=path(dir,sel) else{return Err("Invalid cache key".into());};
    let bars=merge_bounded(&read(dir,sel),bars,interval_ms(&sel.interval),now_ms());
    if bars.is_empty(){return Ok(());}
    fs::create_dir_all(dir).map_err(|e|e.to_string())?;
    let temp=file.with_extension("tmp");
    let result=(||->Result<(),String>{
        let bytes=serde_json::to_vec(&bars).map_err(|e|e.to_string())?;
        if bytes.len() as u64>MAX_BYTES {return Err("Cache size bound exceeded".into());}
        let mut f=OpenOptions::new().create(true).truncate(true).write(true).open(&temp).map_err(|e|e.to_string())?;
        f.write_all(&bytes).and_then(|_|f.sync_all()).map_err(|e|e.to_string())?;
        drop(f);
        fs::rename(&temp,&file).map_err(|e|e.to_string())?;
        Ok(())
    })();
    if result.is_err(){let _=fs::remove_file(&temp);}
    result?;
    // Evict least recently written cache keys, never unrelated files.
    let mut keys=Vec::new();
    for entry in fs::read_dir(dir).map_err(|e|e.to_string())?.flatten(){
        let p=entry.path();
        let Some(name)=p.file_stem().and_then(|s|s.to_str()) else{continue};
        let Some((symbol,interval))=name.rsplit_once('-') else{continue};
        if p.extension().and_then(|x|x.to_str())!=Some("json")
            || !(Selection{source:Source::Binance,symbol:symbol.into(),interval:interval.into()}).valid()
            || !entry.file_type().is_ok_and(|t|t.is_file()){continue;}
        keys.push((entry.metadata().and_then(|m|m.modified()).ok(),p));
    }
    keys.sort_by(|a,b| (a.1==file,a.0).cmp(&(b.1==file,b.0)));
    let excess=keys.len().saturating_sub(MAX_FILES);
    for (_,p) in keys.into_iter().take(excess){fs::remove_file(p).map_err(|e|e.to_string())?;}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bar(time:u64,close:f64)->Candle {
        Candle{time,open:1.,high:3.,low:1.,close,volume:1.,closed:true}
    }
    #[test]
    fn merge_overlap_gap_and_bounds(){
        let dt=60_000;
        let old=vec![bar(0,1.),bar(dt,1.),bar(dt*2,1.)];
        let new=vec![bar(dt,2.),bar(dt*2,2.),bar(dt*3,2.)];
        let merged=merge_bounded(&old,&new,dt,dt*4);
        assert_eq!(merged.len(),4);
        assert_eq!(merged[1].close,2.);
        let gap=merge_bounded(&merged,&[bar(dt*5,1.),bar(dt*6,1.)],dt,dt*7);
        assert_eq!(gap.len(),6);
        assert_eq!(&gap[continuous_start(&gap,dt)..],&[bar(dt*5,1.),bar(dt*6,1.)]);
        assert_eq!(gap[0].time,0);
        let future=merge_bounded(&[],&[bar(dt*7,1.),Candle{closed:false,..bar(dt*6,1.)}],dt,dt*7);
        assert!(future.is_empty());
        let large:Vec<_>=(0..MAX_HISTORY+10).map(|i|bar(i as u64*dt,1.)).collect();
        assert_eq!(merge_bounded(&[],&large,dt,(MAX_HISTORY as u64+10)*dt).len(),MAX_HISTORY);
    }
    #[tokio::test]
    async fn coalesced_checkpoints_preserve_accepted_older_pages_after_reselection(){
        let dir=std::env::temp_dir().join(format!("terminal-history-batch-{}-{}",std::process::id(),now_ms()));
        let sel=Selection{interval:"1m".into(),..Default::default()};
        let (cache,writer)=HistoryCache::start(&dir);
        cache.enqueue(&sel,Arc::new(vec![bar(0,1.),bar(60_000,1.)]));
        cache.enqueue(&sel,Arc::new(vec![bar(60_000,2.),bar(240_000,2.)]));
        drop(cache);writer.await.unwrap();
        let saved=read(&dir.join("history-v1"),&sel);
        assert_eq!(saved.len(),3);
        assert_eq!(saved[0].time,0);
        assert_eq!(saved[1].close,2.);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn storage_isolated_and_repairs_overlap_on_reload(){
        let dir=std::env::temp_dir().join(format!("terminal-history-{}-{}",std::process::id(),now_ms()));
        let sel=Selection{interval:"1m".into(),..Default::default()};
        save(&dir,&sel,&[bar(0,1.),bar(60_000,1.)]).unwrap();
        save(&dir,&sel,&[bar(60_000,2.),bar(120_000,2.)]).unwrap();
        let cached=read(&dir,&sel);
        assert_eq!(cached.len(),3);
        assert_eq!(cached[1].close,2.);
        save(&dir,&sel,&[bar(240_000,1.)]).unwrap();
        let gapped=read(&dir,&sel);
        assert_eq!(gapped.len(),4);
        assert_eq!(continuous_start(&gapped,60_000),3);
        save(&dir,&sel,&[bar(180_000,1.)]).unwrap();
        assert_eq!(continuous_start(&read(&dir,&sel),60_000),0);
        assert!(read(&dir,&Selection{source:Source::Demo,..sel.clone()}).is_empty());
        assert!(read(&dir,&Selection{symbol:"ETHUSDT".into(),..sel.clone()}).is_empty());
        fs::write(path(&dir,&sel).unwrap(),"broken JSON").unwrap();
        assert!(read(&dir,&sel).is_empty());
        assert!(save(&dir,&Selection{source:Source::Demo,..sel},&[bar(0,1.)]).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
