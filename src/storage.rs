//! Durable, separate paper ledgers. Synchronous writes are performed on a blocking worker.
use crate::{market::Source,paper::Account};
use std::{fs::{self,OpenOptions},io::{self,Write},path::{Path,PathBuf}};

#[derive(Clone,Debug)]
pub struct Store { dir:PathBuf }
impl Store {
    pub fn open() -> io::Result<Self> {
        let dir=std::env::var_os("TRADING_TERMINAL_DATA_DIR").map(PathBuf::from)
            .or_else(||std::env::var_os("LOCALAPPDATA").map(|p|PathBuf::from(p).join("TradingTerminal")))
            .unwrap_or_else(||PathBuf::from("data"));
        fs::create_dir_all(&dir)?;
        Ok(Self{dir})
    }
    pub fn directory(&self)->&Path { &self.dir }
    fn file(&self,source:Source)->PathBuf {
        self.dir.join(match source {Source::Demo=>"demo-paper-v1.json",Source::Binance=>"binance-paper-v1.json"})
    }
    pub fn load(&self,source:Source)->Result<Account,String> {
        match fs::read(self.file(source)) {
            Ok(bytes)=>serde_json::from_slice(&bytes).map_err(|e|format!("Invalid paper ledger (will not overwrite): {e}")),
            Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(Account::default()),
            Err(e)=>Err(format!("Read paper ledger: {e}")),
        }
    }
    pub fn save(&self,source:Source,account:&Account)->Result<(),String> {
        let path=self.file(source);
        let temp=path.with_extension("tmp");
        let bytes=serde_json::to_vec(account).map_err(|e|e.to_string())?;
        let result=(||->io::Result<()> {
            let mut file=OpenOptions::new().create(true).truncate(true).write(true).open(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            // Rename only after a complete synced temporary file. Windows replacement is
            // handled by std::fs::rename; a failed replacement preserves the old ledger.
            fs::rename(&temp,&path)?;
            Ok(())
        })();
        if result.is_err() { let _=fs::remove_file(&temp); }
        result.map_err(|e|format!("Save paper ledger: {e}"))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::market::{Book,Level,now_ms};
    use crate::paper::Side;
    use rust_decimal::Decimal;
    #[test] fn ledger_survives_reload_and_accounts_stay_separate() {
        let dir=std::env::temp_dir().join(format!("terminal-ledger-{}-{}",std::process::id(),now_ms()));
        fs::create_dir_all(&dir).unwrap();
        let store=Store{dir:dir.clone()};
        let mut a=store.load(Source::Binance).unwrap();
        let b=Book{bids:vec![Level{price:Decimal::from(99),quantity:Decimal::from(10)}],asks:vec![Level{price:Decimal::from(101),quantity:Decimal::from(10)}]};
        a.execute("BTCUSDT",Side::Buy,Decimal::ONE,&b,(1,1),&crate::instrument::InstrumentRules::demo()).unwrap();
        store.save(Source::Binance,&a).unwrap();
        let mut restored=store.load(Source::Binance).unwrap();
        assert_eq!(restored.quantity("BTCUSDT"),Decimal::ONE);
        assert_eq!(restored.view().cash,a.view().cash);
        assert_eq!(store.load(Source::Demo).unwrap().quantity("BTCUSDT"),Decimal::ZERO);
        // Snapshot IDs are session-local and intentionally not persisted.
        restored.execute("BTCUSDT",Side::Sell,Decimal::ONE,&b,(1,1),&crate::instrument::InstrumentRules::demo()).unwrap();
        store.save(Source::Binance,&restored).unwrap();
        assert_eq!(store.load(Source::Binance).unwrap().quantity("BTCUSDT"),Decimal::ZERO);
        fs::remove_dir_all(dir).unwrap();
    }
}
