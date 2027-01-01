#![cfg_attr(all(windows, feature = "desktop", not(test)), windows_subsystem = "windows")]

#[cfg(all(windows, feature = "desktop"))]
mod desktop;
mod market;
mod background;
mod instrument;
mod history;
mod backfill;
mod depth;
mod paper;
mod portfolio;
mod research;
mod storage;
mod automation;
mod screener;

use axum::{extract::{State, Request, Query}, http::{header, HeaderMap, StatusCode}, middleware::{self,Next},
    response::{Html, IntoResponse, Response}, routing::{get,post}, Json, Router};
use market::{Market,Selection,Shared,Source};
use paper::{Account,Side};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{json,Value};
use std::{collections::BTreeMap,sync::{Arc,Mutex}, str::FromStr,time::Instant};
use tokio::sync::{watch, Mutex as AsyncMutex};
use automation::Automation;

pub struct Engine { market:Market, demo:Account, binance:Account, automation:Automation, paper_error:Option<String>,
    background:BTreeMap<String,Market>, generation_counter:u64,
    demo_marks:BTreeMap<String,Decimal>,rest_retry_until:Option<Instant> }
impl Engine {
    fn new(sel:Selection,demo:Account,binance:Account)->Self {
        let generation=market::now_ms();
        Self {market:Market::new(sel,generation),demo,binance,automation:Automation::default(),paper_error:None,
            background:BTreeMap::new(),generation_counter:generation,demo_marks:BTreeMap::new(),rest_retry_until:None}
    }
    fn next_generation(&mut self)->u64 {self.generation_counter+=1;self.generation_counter}
    fn feeds(&self)->impl Iterator<Item=&Market>{std::iter::once(&self.market).chain(self.background.values())}
    fn tracking(&self)->BTreeMap<String,Value>{
        let mut result=BTreeMap::new();
        for m in self.feeds(){
            let age=m.last_book.map(|t|t.elapsed().as_millis() as u64);
            let status=if m.fresh(){"live"}else if m.status=="ready"{"stale"}else{m.status};
            result.insert(m.selection.symbol.clone(),json!({"status":status,"age_ms":age,"detail":m.detail,
                "background":m.generation!=self.market.generation,"market_ready":m.fresh()&&m.instrument.is_some(),"limit_ready":m.fresh()&&m.instrument.as_ref().is_some_and(|r|r.limit.is_some())}));
        }
        for symbol in self.account(self.market.selection.source).tracked_symbols(){
            result.entry(symbol).or_insert_with(||json!({"status":"queued","detail":"Waiting for a background subscription slot","background":true,"market_ready":false,"limit_ready":false}));
        }
        result
    }
    fn account_mut(&mut self,source:Source)->&mut Account { match source {Source::Demo=>&mut self.demo,Source::Binance=>&mut self.binance} }
    fn account(&self,source:Source)->&Account { match source {Source::Demo=>&self.demo,Source::Binance=>&self.binance} }
}
#[derive(Clone)]
struct App {
    engine:Shared, config:watch::Sender<(Selection,u64)>,
    store:storage::Store, execution:Arc<AsyncMutex<()>>, portfolio:portfolio::Tracker,
    screener:Arc<AsyncMutex<screener::Cache>>, client:reqwest::Client,
}
type ApiError=(StatusCode,Json<Value>);
fn err(message:impl Into<String>)->ApiError { (StatusCode::BAD_REQUEST,Json(json!({"error":message.into()}))) }
fn guard(headers:&HeaderMap)->Result<(),ApiError> {
    if headers.get("x-terminal-request").and_then(|v|v.to_str().ok())!=Some("1") {
        return Err((StatusCode::FORBIDDEN,Json(json!({"error":"Local terminal header required"}))));
    }
    Ok(())
}
// Restrict Host to loopback (DNS-rebinding defense); no CORS allowance.
async fn loopback(request:Request,next:Next)->Response {
    let host=request.headers().get(header::HOST).and_then(|v|v.to_str().ok()).unwrap_or("");
    if host!="127.0.0.1:8765" && host!="localhost:8765" {
        return (StatusCode::FORBIDDEN,"Local terminal only").into_response();
    }
    let mut response=next.run(request).await;
    response.headers_mut().insert(header::CACHE_CONTROL,header::HeaderValue::from_static("no-store"));
    response.headers_mut().insert(header::HeaderName::from_static("x-content-type-options"),header::HeaderValue::from_static("nosniff"));
    response.headers_mut().insert(header::HeaderName::from_static("content-security-policy"),header::HeaderValue::from_static("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'"));
    response
}
async fn index()->Html<&'static str> { Html(include_str!("../web/index.html")) }
async fn css()->impl IntoResponse { ([(header::CONTENT_TYPE,"text/css; charset=utf-8")],include_str!("../web/style.css")) }
async fn js()->impl IntoResponse { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")],include_str!("../web/app.js")) }
#[derive(Default, Deserialize)]
struct Cursor {
    generation: Option<u64>,
    revision: Option<u64>,
    fill: Option<u64>,
}
async fn snapshot(State(app):State<App>, Query(cursor):Query<Cursor>)->Json<Value> {
    let (m,account,automation,tail,same_fills,fill_id,paper_error,tracking)={
        let e=app.engine.lock().expect("engine lock");
        let a = e.account(e.market.selection.source);
        let same = cursor.generation == Some(e.market.generation);
        let tail = same && cursor.revision == Some(e.market.history_revision) && !e.market.candles.is_empty();
        let same_fills = same && cursor.fill == Some(a.fill_id());
        let mut m = e.market.clone();
        if m.selection.source==Source::Demo {
            m.research_bars=m.candles.iter().filter(|c|c.closed).count();
            m.history_total=m.research_bars;
            m.history_oldest=m.candles.iter().find(|c|c.closed).map(|c|c.time);
            m.research_start=m.history_oldest;
            m.history_latest=m.candles.iter().rev().find(|c|c.closed).map(|c|c.time);
        }
        if tail { m.candles = vec![*m.candles.last().unwrap()]; }
        (m, a.snapshot(!same_fills), e.automation.clone(), tail, same_fills, a.fill_id(),e.paper_error.clone(),e.tracking())
    };
    let age=m.last_book.map(|t|t.elapsed().as_millis() as u64);
    let fresh=m.fresh();
    Json(json!({"tail":tail,"same_fills":same_fills,"fill_id":fill_id,"market":m,"fresh":fresh,"book_age_ms":age,"account":account,"automation":automation,"paper_error":paper_error,"tracking":tracking,"background_limit":background::MAX_BACKGROUND,
        "symbols":market::SYMBOLS,"intervals":market::INTERVALS,"initial_cash":paper::INITIAL_CASH,"fee_bps":paper::FEE_BPS,"max_order_notional":paper::MAX_ORDER_NOTIONAL}))
}
async fn select_market(State(app):State<App>,headers:HeaderMap,Json(sel):Json<Selection>)->Result<Json<Value>,ApiError> {
    guard(&headers)?;
    if !sel.valid() { return Err(err("Unsupported symbol or interval")); }
    let _gate=app.execution.lock().await;
    let mut e=app.engine.lock().expect("engine lock");
    if e.market.selection==sel { return Ok(Json(json!({"generation":e.market.generation}))); }
    e.automation.stop("Market selection changed; automation stopped");
    e.paper_error=None;
    let generation=e.next_generation();
    // Fence any worker whose source or role no longer matches before releasing
    // the lock. The supervisor aborts its socket at the next tick.
    e.background.retain(|symbol,m|m.selection.source==sel.source&&symbol!=&sel.symbol);
    e.market=Market::new(sel.clone(),generation);
    app.config.send_replace((sel,generation));
    Ok(Json(json!({"generation":generation})))
}
#[derive(Deserialize)]
struct Order {
    side:Side, quantity:String, generation:u64,
    #[serde(default)]
    use_max:bool,
}
#[derive(Deserialize)]
struct MaxOrder { side:Side, generation:u64, #[serde(default="full_percent")] percent:u32, limit_price:Option<String>, #[serde(default)] protective:bool }
fn full_percent()->u32 {100}
async fn max_order(State(app):State<App>,headers:HeaderMap,Json(req):Json<MaxOrder>)->Result<Json<Value>,ApiError>{
    guard(&headers)?;
    let e=app.engine.lock().expect("engine lock");
    if e.market.generation!=req.generation || !e.market.fresh(){return Err(err("Market selection changed or order book is stale"));}
    if !(1..=100).contains(&req.percent) {return Err(err("Percentage must be between 1 and 100"));}
    let m=&e.market;
    let rules=m.instrument.as_ref().ok_or_else(||err("Instrument metadata unavailable"))?;
    let account=e.account(m.selection.source);
    if req.protective {
        if req.side!=Side::Sell || req.limit_price.is_some(){return Err(err("Protective orders are sell-only"));}
        let bid=m.book.bids.first().ok_or_else(||err("No fresh best bid"))?.price;
        let qty=account.max_protective_quantity(&m.selection.symbol,bid,rules,req.percent);
        return Ok(Json(json!({"quantity":qty.to_string()})));
    }
    if let Some(price)=req.limit_price {
        let price=Decimal::from_str(&price).map_err(|_|err("Enter a decimal limit price"))?;
        let limit=rules.limit.as_ref().ok_or_else(||err("Limit orders unavailable for this instrument"))?;
        limit.validate_price(price).map_err(err)?;
        let qty=account.max_limit_quantity(&m.selection.symbol,req.side,price,limit,req.percent);
        return Ok(Json(json!({"quantity":qty.to_string()})));
    }
    let maximum=account.max_quantity(&m.selection.symbol,req.side,&m.book,rules);
    let qty=account.permitted_fraction(&m.selection.symbol,req.side,&m.book,rules,maximum,Decimal::new(req.percent as i64,2));
    Ok(Json(json!({"quantity":qty.to_string()})))
}
fn prepare_fill(e:&Engine,side:Side,qty:Decimal,generation:u64)->Result<(Source,Account,paper::Fill),String>{
    if e.market.generation!=generation{return Err("Market selection changed; review the order again".into());}
    if !e.market.fresh(){return Err("Order book is stale or disconnected".into());}
    let source=e.market.selection.source;let symbol=&e.market.selection.symbol;
    let key=e.market.execution_key().ok_or("No order book")?;
    let mut candidate=e.account(source).clone();
    let rules=e.market.instrument.as_ref().ok_or("Instrument metadata unavailable")?;
    let fill=candidate.execute(symbol,side,qty,&e.market.book,key,rules)?;
    Ok((source,candidate,fill))
}
// All order/control callers hold the execution gate. Persist outside the feed lock;
 // commit the resulting account only after the durable write succeeds.
async fn commit_account(app:&App,source:Source,mut account:Account)->Result<(),String>{
    let store=app.store.clone();let persisted=account.clone();
    tokio::task::spawn_blocking(move||store.save(source,&persisted)).await.map_err(|e|e.to_string())??;
    let mut e=app.engine.lock().expect("engine lock");
    // Market data can advance while the candidate is on the blocking writer.
    // Keep fresher marks for every still-held asset, not only the chart symbol.
    account.merge_marks(e.account(source));
    for m in e.feeds().filter(|m|m.selection.source==source&&m.fresh()){
        if let (Some(mark),Some(time))=(m.book.mid(),m.last_book_ms){account.mark_at(&m.selection.symbol,mark,time);}
    }
    *e.account_mut(source)=account;e.paper_error=None;Ok(())
}
async fn paper_order(State(app):State<App>,headers:HeaderMap,Json(order):Json<Order>)->Result<Json<paper::Fill>,ApiError>{
    guard(&headers)?;
    let qty=Decimal::from_str(&order.quantity).map_err(|_|err("Enter a decimal quantity"))?;
    // A dropped HTTP response must not separate a successful write from its in-memory commit.
    tokio::spawn(async move {
    let _gate=app.execution.lock().await;
    let (source,account,fill)={
        let e=app.engine.lock().expect("engine lock");
        if e.automation.running{return Err(err("Stop automation before placing a manual paper order"));}
        let size = if order.use_max {
            let m = &e.market;
            if m.generation!=order.generation || !m.fresh(){return Err(err("Market selection changed or order book is stale"));}
            let rules=m.instrument.as_ref().ok_or_else(||err("Instrument metadata unavailable"))?;
            rules.validate_quantity(qty).map_err(err)?;
            let limit = e.account(m.selection.source).max_quantity(&m.selection.symbol, order.side, &m.book,rules);
            if limit.is_zero() { return Err(err("No available simulated quantity")); }
            qty.min(limit)
        } else { qty };
        prepare_fill(&e,order.side,size,order.generation).map_err(err)?
    };
    commit_account(&app,source,account).await.map_err(err)?;
    Ok(Json(fill))
    }).await.map_err(|e|err(e.to_string()))?
}
#[derive(Deserialize)]
struct LimitRequest {side:Side,quantity:String,price:String,generation:u64,#[serde(default)]use_max:bool}
async fn paper_limit(State(app):State<App>,headers:HeaderMap,Json(req):Json<LimitRequest>)->Result<Json<paper::LimitOrder>,ApiError>{
    guard(&headers)?;
    let qty=Decimal::from_str(&req.quantity).map_err(|_|err("Enter a decimal quantity"))?;
    let price=Decimal::from_str(&req.price).map_err(|_|err("Enter a decimal limit price"))?;
    tokio::spawn(async move {
        let _gate=app.execution.lock().await;
        let (source,account,order)={
            let e=app.engine.lock().expect("engine lock");
            let m=&e.market;
            if m.generation!=req.generation || !m.fresh(){return Err(err("Market selection changed or order book is stale"));}
            if e.automation.running{return Err(err("Stop automation before placing paper orders"));}
            let rules=m.instrument.as_ref().and_then(|r|r.limit.as_ref()).ok_or_else(||err("Limit orders unavailable for this instrument"))?;
            let mut account=e.account(m.selection.source).clone();
            let qty=if req.use_max {
                rules.validate_price(price).map_err(err)?;
                qty.min(account.max_limit_quantity(&m.selection.symbol,req.side,price,rules,100))
            } else {qty};
            let order=account.place_limit(&m.selection.symbol,req.side,qty,price,rules).map_err(err)?;
            (m.selection.source,account,order)
        };
        commit_account(&app,source,account).await.map_err(err)?;
        Ok(Json(order))
    }).await.map_err(|e|err(e.to_string()))?
}
#[derive(Deserialize)]
struct ProtectionRequest {side:Side,kind:paper::ProtectionKind,quantity:String,value:String,generation:u64,#[serde(default)]use_max:bool}
async fn paper_protection(State(app):State<App>,headers:HeaderMap,Json(req):Json<ProtectionRequest>)->Result<Json<paper::LimitOrder>,ApiError>{
    guard(&headers)?;
    if req.side!=Side::Sell{return Err(err("Protective orders are sell-only"));}
    let qty=Decimal::from_str(&req.quantity).map_err(|_|err("Enter a decimal quantity"))?;
    let value=Decimal::from_str(&req.value).map_err(|_|err("Enter a decimal stop price or trailing percentage"))?;
    tokio::spawn(async move {
        let _gate=app.execution.lock().await;
        let (source,account,order)={
            let e=app.engine.lock().expect("engine lock");
            let m=&e.market;
            if m.generation!=req.generation || !m.fresh(){return Err(err("Market selection changed or order book is stale"));}
            if e.automation.running{return Err(err("Stop automation before placing paper orders"));}
            let rules=m.instrument.as_ref().ok_or_else(||err("Instrument metadata unavailable"))?;
            let bid=m.book.bids.first().ok_or_else(||err("No fresh best bid"))?.price;
            let mut account=e.account(m.selection.source).clone();
            let qty=if req.use_max {
                rules.validate_quantity(qty).map_err(err)?;
                qty.min(account.max_protective_quantity(&m.selection.symbol,bid,rules,100))
            }else{qty};
            let order=account.place_protection(&m.selection.symbol,qty,req.kind,value,bid,rules).map_err(err)?;
            (m.selection.source,account,order)
        };
        commit_account(&app,source,account).await.map_err(err)?;
        Ok(Json(order))
    }).await.map_err(|e|err(e.to_string()))?
}
#[derive(Deserialize)]
struct CancelRequest {id:u64,generation:u64}
async fn paper_cancel(State(app):State<App>,headers:HeaderMap,Json(req):Json<CancelRequest>)->Result<Json<paper::LimitOrder>,ApiError>{
    guard(&headers)?;
    tokio::spawn(async move {
        let _gate=app.execution.lock().await;
        let (source,account,order)={
            let e=app.engine.lock().expect("engine lock");
            if e.market.generation!=req.generation{return Err(err("Market selection changed; review open orders again"));}
            let source=e.market.selection.source;
            let mut account=e.account(source).clone();
            let order=account.cancel_limit(req.id).map_err(err)?;
            (source,account,order)
        };
        commit_account(&app,source,account).await.map_err(err)?;
        Ok(Json(order))
    }).await.map_err(|e|err(e.to_string()))?
}
// Round-robin across current and background feeds. One durable fill per pass;
// do not let a frequently changing chart book starve other working markets.
fn prepare_resting(e:&Engine,cursor:&mut usize)->Result<Option<(Source,Account)>,String>{
    let source=e.market.selection.source;
    if e.automation.running{return Ok(None);}
    let account=e.account(source);
    if !account.has_open_orders(){return Ok(None);}
    let markets:Vec<_>=e.feeds().collect();
    let start=*cursor%markets.len();
    for offset in 0..markets.len(){
        let index=(start+offset)%markets.len();
        let m=markets[index];
        if m.selection.source!=source || !m.fresh() || !account.has_orders_for(&m.selection.symbol){continue;}
        let Some(rules)=m.instrument.as_ref() else{continue};
        let Some(key)=m.execution_key() else{continue};
        if !account.needs_resting_update(&m.selection.symbol,&m.book,key,rules){continue;}
        let mut candidate=account.clone();
        *cursor=index+1;
        if candidate.process_resting(&m.selection.symbol,&m.book,key,rules)?{
            return Ok(Some((source,candidate)));
        }
    }
    *cursor=start+1;
    Ok(None)
}
async fn resting_loop(app:App){
    let mut cursor=0;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let _gate=app.execution.lock().await;
        let candidate={
            let mut e=app.engine.lock().expect("engine lock");
            match prepare_resting(&e,&mut cursor){
                Ok(candidate)=>candidate,
                Err(message)=>{e.paper_error=Some(message);None}
            }
        };
        if let Some((source,account))=candidate {
            if let Err(message)=commit_account(&app,source,account).await {
                app.engine.lock().expect("engine lock").paper_error=Some(format!("Resting order not committed: {message}"));
                drop(_gate);
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        }
    }
}
#[derive(Deserialize)]
struct Backtest { generation:u64, #[serde(default)] lookback_bars:Option<usize>, #[serde(flatten)] rules:research::Rules, #[serde(flatten)] assumptions:research::Assumptions }
fn research_candles(app:&App,generation:u64,lookback:Option<usize>)->Result<Vec<market::Candle>,ApiError>{
    if lookback.is_some_and(|n|n==0||n>history::MAX_HISTORY){return Err(err("Invalid historical lookback"));}
    let (bars,start)={
        let e=app.engine.lock().expect("engine lock");
        if e.market.generation!=generation{return Err(err("Selection changed; run again"));}
        if e.market.selection.source==Source::Demo{(Arc::new(e.market.candles.iter().copied().filter(|c|c.closed).collect()),0)}
        else{(e.market.archive.clone(),e.market.archive_start)}
    };
    let start=start.max(bars.len().saturating_sub(lookback.unwrap_or(history::MAX_HISTORY)));
    Ok(bars[start..].to_vec())
}
#[derive(Deserialize)]
struct HistoryRequest{generation:u64,target:usize}
#[derive(Deserialize)]
struct HistoryCancel{generation:u64}
#[derive(Deserialize)]
struct HistoryQuery{generation:u64,before:Option<u64>,after:Option<u64>}
async fn history_start(State(app):State<App>,headers:HeaderMap,Json(req):Json<HistoryRequest>)->Result<Json<backfill::Progress>,ApiError>{
    guard(&headers)?;let mut e=app.engine.lock().expect("engine lock");
    if e.market.generation!=req.generation{return Err(err("Selection changed; review history request"));}
    backfill::queue(&mut e.market,req.target,false).map_err(err)?;
    Ok(Json(e.market.history_job.clone()))
}
async fn history_cancel(State(app):State<App>,headers:HeaderMap,Json(req):Json<HistoryCancel>)->Result<Json<backfill::Progress>,ApiError>{
    guard(&headers)?;let mut e=app.engine.lock().expect("engine lock");
    if e.market.generation!=req.generation{return Err(err("Selection changed; review history request"));}
    if !backfill::cancel(&mut e.market){return Err(err("No active history download"));}
    Ok(Json(e.market.history_job.clone()))
}
async fn history_page(State(app):State<App>,Query(q):Query<HistoryQuery>)->Result<Json<backfill::ArchivePage>,ApiError>{
    let e=app.engine.lock().expect("engine lock");
    if e.market.generation!=q.generation{return Err(err("Selection changed; reopen historical chart"));}
    Ok(Json(backfill::page(&e.market,q.before,q.after).map_err(err)?))
}
async fn backtest(State(app):State<App>,headers:HeaderMap,Json(req):Json<Backtest>)->Result<Json<research::Report>,ApiError>{
    guard(&headers)?;
    let candles=research_candles(&app,req.generation,req.lookback_bars)?;
    let report=tokio::task::spawn_blocking(move||research::run_backtest(&candles,&req.rules,&req.assumptions)).await.map_err(|e|err(e.to_string()))?.map_err(err)?;
    Ok(Json(report))
}
async fn optimize(State(app):State<App>,headers:HeaderMap,Json(req):Json<Backtest>)->Result<Json<research::Optimization>,ApiError>{
    guard(&headers)?;
    let candles=research_candles(&app,req.generation,req.lookback_bars)?;
    let result=tokio::task::spawn_blocking(move||research::optimize(&candles,&req.rules,&req.assumptions)).await.map_err(|e|err(e.to_string()))?.map_err(err)?;
    Ok(Json(result))
}
#[derive(Deserialize)]
struct StartAutomation{generation:u64,#[serde(default)] loss_limit:Decimal,#[serde(flatten)] rules:research::Rules}
async fn start_automation(State(app):State<App>,headers:HeaderMap,Json(req):Json<StartAutomation>)->Result<Json<Automation>,ApiError>{
    guard(&headers)?;req.rules.validate().map_err(err)?;
    if req.loss_limit < Decimal::ZERO || req.loss_limit > Decimal::from(1_000_000) {
        return Err(err("Invalid session loss limit"));
    }
    let _gate=app.execution.lock().await;
    let mut e=app.engine.lock().expect("engine lock");
    if e.automation.running{return Err(err("Automation already running"));}
    if !e.market.fresh()||e.market.generation!=req.generation{return Err(err("Choose a connected market"));}
    if e.account(e.market.selection.source).has_open_orders(){return Err(err("Cancel open paper orders before starting automation"));}
    if e.account(e.market.selection.source).quantity(&e.market.selection.symbol)>Decimal::ZERO{return Err(err("Close the current market's manual paper position before starting automation"));}
    let closed=if e.market.selection.source==Source::Binance{e.market.research_bars}else{e.market.research_history().iter().filter(|c|c.closed).count()};
    if closed<req.rules.warmup(){return Err(err("Not enough closed candles"));}
    let last=e.market.research_history().iter().rev().find(|c|c.closed).map(|c|c.time);
    let baseline = e.account(e.market.selection.source).session_value(&e.market.selection.symbol);
    e.automation=Automation{running:true,baseline,loss_limit:req.loss_limit,session_pnl:Decimal::ZERO,generation:req.generation,market:e.market.selection.symbol.clone(),rules:Some(req.rules),last_candle:last,executions:0,message:"Waiting for the next closed candle".into()};
    Ok(Json(e.automation.clone()))
}
async fn stop_automation(State(app):State<App>,headers:HeaderMap)->Result<Json<Automation>,ApiError>{
    guard(&headers)?;
    let _gate=app.execution.lock().await;
    let mut e=app.engine.lock().expect("engine lock");
    e.automation.stop("Stopped; any remaining paper position can be managed manually");
    Ok(Json(e.automation.clone()))
}
async fn automation_loop(app:App){
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let _gate=app.execution.lock().await;
        let candidate={
            let mut e=app.engine.lock().expect("engine lock");
            if !e.automation.running{continue;}
            if !e.market.fresh(){e.automation.message="Paused: waiting for fresh market data".into();continue;}
            if e.market.generation!=e.automation.generation{e.automation.stop("Market changed");continue;}
            let value = e.account(e.market.selection.source).session_value(&e.market.selection.symbol);
            if e.automation.check_loss(value) {continue;}
            if e.automation.message.starts_with("Paused") { e.automation.message="Waiting for the next closed candle".into(); }
            let Some(last)=e.market.research_history().iter().rev().find(|c|c.closed).copied() else{continue};
            if (if e.market.selection.source==Source::Binance{e.market.research_bars}else{e.market.research_history().iter().filter(|c|c.closed).count()})<e.automation.rules.as_ref().expect("running strategy").warmup() {
                e.automation.message="Paused: waiting for continuous closed-candle history".into();continue;
            }
            if e.automation.last_candle.is_some_and(|t|t>=last.time){continue;}
            e.automation.last_candle=Some(last.time);
            let rules=e.automation.rules.clone().expect("running strategy");
            let source=e.market.selection.source;let symbol=e.market.selection.symbol.clone();
            let acct=e.account(source);let position=acct.position(&symbol);
            let quantity=position.as_ref().map(|p|p.quantity).unwrap_or_default();
            let signal=research::latest_signal(e.market.research_history(),&rules);
            let pnl_pct=position.as_ref().and_then(|p|{
                use rust_decimal::prelude::ToPrimitive;
                let cost=p.cost.to_f64()?;let q=p.quantity.to_f64()?;
                (cost>0.0).then_some((last.close*q/cost-1.0)*100.0)
            }).unwrap_or(0.0);
            let protective=quantity>Decimal::ZERO&&((rules.stop_loss_pct>0.0&&pnl_pct<=-rules.stop_loss_pct)||(rules.take_profit_pct>0.0&&pnl_pct>=rules.take_profit_pct));
            let side=if quantity==Decimal::ZERO && signal==research::Signal::Enter {Side::Buy}
                else if quantity>Decimal::ZERO && (signal==research::Signal::Exit||protective){Side::Sell}
                else {e.automation.message="Evaluated closed candle; no order".into();continue;};
            let instrument=e.market.instrument.as_ref().expect("fresh market metadata");
            let maximum=acct.max_quantity(&symbol,side,&e.market.book,instrument);
            let fraction=if side==Side::Buy { Decimal::from_str(&format!("{:.6}",rules.allocation_pct/100.0)).unwrap_or(Decimal::ZERO) } else {Decimal::ONE};
            let qty=acct.permitted_fraction(&symbol,side,&e.market.book,instrument,maximum,fraction);
            match prepare_fill(&e,side,qty.normalize(),e.market.generation){
                Ok(candidate)=>candidate,
                Err(message)=>{e.automation.message=format!("Paper order skipped: {message}");continue;}
            }
        };
        let (source,account,fill)=candidate;
        let result=commit_account(&app,source,account).await;
        let mut e=app.engine.lock().expect("engine lock");
        match result {
            Ok(())=>{e.automation.executions+=1;e.automation.message=format!("Simulated {:?} {} {}",fill.side,fill.quantity,fill.symbol);},
            Err(message)=>e.automation.stop(format!("Persistence error: {message}")),
        }
    }
}
#[derive(Deserialize)]
struct PortfolioQuery {source:Source,range:portfolio::Range,#[serde(default)]full:bool}
async fn equity_history(State(app):State<App>,Query(q):Query<PortfolioQuery>)->Json<portfolio::View>{
    Json(app.portfolio.view(q.source,q.range,q.full))
}
async fn market_screener(State(app):State<App>)->Json<screener::View>{
    let mut cache=app.screener.lock().await;
    Json(cache.read(&app.client).await)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let result = run();
    #[cfg(all(windows, feature = "desktop"))]
    if let Err(ref error) = result {
        desktop::show_error(&error.to_string());
    }
    result
}

#[tokio::main]
async fn run() -> Result<(),Box<dyn std::error::Error>> {
    let mut selection=Selection::default();
    if std::env::args().any(|arg| arg == "--demo") { selection.source = Source::Demo; }
    let store=storage::Store::open()?;
    let demo=store.load(Source::Demo).map_err(std::io::Error::other)?;
    let binance=store.load(Source::Binance).map_err(std::io::Error::other)?;
    println!("Paper data: {}",store.directory().display());
    let engine=Arc::new(Mutex::new(Engine::new(selection.clone(),demo,binance)));
    let generation = engine.lock().expect("engine lock").market.generation;
    let(config,rx)=watch::channel((selection,generation));
    let listener=tokio::net::TcpListener::bind("127.0.0.1:8765").await?;
    let (cache,history_writer)=history::HistoryCache::start(store.directory());
    let history_client=reqwest::Client::builder().timeout(std::time::Duration::from_secs(12)).build()?;
    let backfill_task=tokio::spawn(backfill::run(engine.clone(),cache.clone(),history_client));
    let market_task=tokio::spawn(market::run(engine.clone(),rx,cache));
    let background_task=tokio::spawn(background::run(engine.clone()));
    let portfolio=portfolio::Tracker::open(store.directory());
    let (portfolio_stop,portfolio_task)=portfolio.start(engine.clone());
    let state=App{engine,config,store,portfolio,execution:Arc::new(AsyncMutex::new(())),
        screener:Arc::new(AsyncMutex::new(screener::Cache::default())),client:reqwest::Client::builder().timeout(std::time::Duration::from_secs(12)).build()?};
    #[cfg(all(windows, feature = "desktop"))]
    let data_dir = state.store.directory().to_owned();
    let shutdown_state = state.clone();
    let automation_task = tokio::spawn(automation_loop(state.clone()));
    let resting_task=tokio::spawn(resting_loop(state.clone()));
    let app=Router::new().route("/",get(index)).route("/style.css",get(css)).route("/app.js",get(js))
        .route("/api/state",get(snapshot)).route("/api/select",post(select_market))
        .route("/api/paper/orders",post(paper_order)).route("/api/paper/max",post(max_order))
        .route("/api/paper/protection",post(paper_protection)).route("/api/paper/limit",post(paper_limit)).route("/api/paper/cancel",post(paper_cancel))
        .route("/api/history/start",post(history_start)).route("/api/history/cancel",post(history_cancel)).route("/api/history/page",get(history_page))
        .route("/api/backtest",post(backtest)).route("/api/optimize",post(optimize))
        .route("/api/automation/start",post(start_automation)).route("/api/automation/stop",post(stop_automation))
        .route("/api/screener",get(market_screener)).route("/api/portfolio",get(equity_history))
        .layer(middleware::from_fn(loopback)).with_state(state);
    println!("Trading Terminal | http://127.0.0.1:8765 | paper trading only");
    let (close, closing) = tokio::sync::oneshot::channel::<()>();
    let mut server = tokio::spawn(async move {
        axum::serve(listener, app).with_graceful_shutdown(async { let _ = closing.await; }).await
    });
    #[cfg(all(windows, feature = "desktop"))]
    let window = desktop::run(&data_dir);
    #[cfg(not(all(windows, feature = "desktop")))]
    tokio::signal::ctrl_c().await?;
    let _ = close.send(());
    let _=portfolio_stop.send(());
    market_task.abort();
    background_task.abort();
    backfill_task.abort();
    let _=market_task.await;
    let _=background_task.await;
    let _=backfill_task.await;
    {let mut e=shutdown_state.engine.lock().expect("engine lock");e.background.clear();e.market.disconnect("Shutting down".into());}
    let _=history_writer.await;
    let _=portfolio_task.await;
    // Let a pending simulated fill finish its durable write before shutting down.
    {
        let _gate = shutdown_state.execution.lock().await;
        automation_task.abort();
        resting_task.abort();
    }
    // Idle WebView and external browser connections can otherwise keep the
    // process alive after the owner has closed the terminal.
    match tokio::time::timeout(std::time::Duration::from_secs(3), &mut server).await {
        Ok(result) => result??,
        Err(_) => {
            server.abort();
            let _ = server.await;
            let _pending_write = shutdown_state.execution.lock().await;
        }
    }
    #[cfg(all(windows, feature = "desktop"))]
    window?;
    Ok(())
}
