mod market;
mod paper;
mod research;
mod storage;
mod automation;
mod screener;

use axum::{extract::{State, Request}, http::{header, HeaderMap, StatusCode}, middleware::{self,Next},
    response::{Html, IntoResponse, Response}, routing::{get,post}, Json, Router};
use market::{Market,Selection,Shared,Source};
use paper::{Account,Side};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{json,Value};
use std::{sync::{Arc,Mutex}, str::FromStr};
use tokio::sync::{watch, Mutex as AsyncMutex};
use automation::Automation;

pub struct Engine { market:Market, demo:Account, binance:Account, automation:Automation }
impl Engine {
    fn new(sel:Selection,demo:Account,binance:Account)->Self { Self {market:Market::new(sel,1),demo,binance,automation:Automation::default()} }
    fn account_mut(&mut self,source:Source)->&mut Account { match source {Source::Demo=>&mut self.demo,Source::Binance=>&mut self.binance} }
    fn account(&self,source:Source)->&Account { match source {Source::Demo=>&self.demo,Source::Binance=>&self.binance} }
}
#[derive(Clone)]
struct App {
    engine:Shared, config:watch::Sender<(Selection,u64)>,
    store:storage::Store, execution:Arc<AsyncMutex<()>>,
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
async fn snapshot(State(app):State<App>)->Json<Value> {
    let (m,account,automation)={
        let e=app.engine.lock().expect("engine lock");
        (e.market.clone(), e.account(e.market.selection.source).view(),e.automation.clone())
    };
    let age=m.last_book.map(|t|t.elapsed().as_millis() as u64);
    let fresh=m.fresh();
    Json(json!({"market":m,"fresh":fresh,"book_age_ms":age,"account":account,"automation":automation,
        "symbols":market::SYMBOLS,"intervals":market::INTERVALS,"fee_bps":paper::FEE_BPS,"max_order_notional":paper::MAX_ORDER_NOTIONAL}))
}
async fn select_market(State(app):State<App>,headers:HeaderMap,Json(sel):Json<Selection>)->Result<Json<Value>,ApiError> {
    guard(&headers)?;
    if !sel.valid() { return Err(err("Unsupported symbol or interval")); }
    let _gate=app.execution.lock().await;
    let mut e=app.engine.lock().expect("engine lock");
    if e.market.selection==sel { return Ok(Json(json!({"generation":e.market.generation}))); }
    e.automation.stop("Market selection changed; automation stopped");
    let generation=e.market.generation+1;
    e.market=Market::new(sel.clone(),generation);
    app.config.send_replace((sel,generation));
    Ok(Json(json!({"generation":generation})))
}
#[derive(Deserialize)]
struct Order { side:Side, quantity:String, generation:u64 }
#[derive(Deserialize)]
struct MaxOrder { side:Side, generation:u64 }
async fn max_order(State(app):State<App>,headers:HeaderMap,Json(req):Json<MaxOrder>)->Result<Json<Value>,ApiError>{
    guard(&headers)?;
    let e=app.engine.lock().expect("engine lock");
    if e.market.generation!=req.generation || !e.market.fresh(){return Err(err("Market selection changed or order book is stale"));}
    let qty=e.account(e.market.selection.source).max_quantity(&e.market.selection.symbol,req.side,&e.market.book);
    Ok(Json(json!({"quantity":qty.to_string()})))
}
fn prepare_fill(e:&Engine,side:Side,qty:Decimal,generation:u64)->Result<(Source,Account,paper::Fill),String>{
    if e.market.generation!=generation{return Err("Market selection changed; review the order again".into());}
    if !e.market.fresh(){return Err("Order book is stale or disconnected".into());}
    let source=e.market.selection.source;let symbol=&e.market.selection.symbol;
    let key=(e.market.generation,e.market.last_book_id.ok_or("No order book")?);
    let mut candidate=e.account(source).clone();
    let fill=candidate.execute(symbol,side,qty,&e.market.book,key)?;
    Ok((source,candidate,fill))
}
// All order/control callers hold the execution gate. Persist outside the feed lock;
 // commit the resulting account only after the durable write succeeds.
async fn commit_fill(app:&App,source:Source,mut account:Account)->Result<(),String>{
    let store=app.store.clone();let persisted=account.clone();
    tokio::task::spawn_blocking(move||store.save(source,&persisted)).await.map_err(|e|e.to_string())??;
    let mut e=app.engine.lock().expect("engine lock");
    if e.market.selection.source==source && e.market.fresh(){
        if let Some(mark)=e.market.book.mid(){account.mark(&e.market.selection.symbol,mark);}
    }
    *e.account_mut(source)=account;Ok(())
}
async fn paper_order(State(app):State<App>,headers:HeaderMap,Json(order):Json<Order>)->Result<Json<paper::Fill>,ApiError>{
    guard(&headers)?;
    let qty=Decimal::from_str(&order.quantity).map_err(|_|err("Enter a decimal quantity"))?;
    let _gate=app.execution.lock().await;
    let (source,account,fill)={
        let e=app.engine.lock().expect("engine lock");
        if e.automation.running{return Err(err("Stop automation before placing a manual paper order"));}
        prepare_fill(&e,order.side,qty,order.generation).map_err(err)?
    };
    commit_fill(&app,source,account).await.map_err(err)?;
    Ok(Json(fill))
}
#[derive(Deserialize)]
struct Backtest { generation:u64, #[serde(flatten)] rules:research::Rules, #[serde(flatten)] assumptions:research::Assumptions }
fn research_candles(app:&App,generation:u64)->Result<Vec<market::Candle>,ApiError>{
    let e=app.engine.lock().expect("engine lock");
    if e.market.generation!=generation{return Err(err("Selection changed; run again"));}
    Ok(e.market.candles.clone())
}
async fn backtest(State(app):State<App>,headers:HeaderMap,Json(req):Json<Backtest>)->Result<Json<research::Report>,ApiError>{
    guard(&headers)?;
    let candles=research_candles(&app,req.generation)?;
    let report=tokio::task::spawn_blocking(move||research::run_backtest(&candles,&req.rules,&req.assumptions)).await.map_err(|e|err(e.to_string()))?.map_err(err)?;
    Ok(Json(report))
}
async fn optimize(State(app):State<App>,headers:HeaderMap,Json(req):Json<Backtest>)->Result<Json<research::Optimization>,ApiError>{
    guard(&headers)?;
    let candles=research_candles(&app,req.generation)?;
    let result=tokio::task::spawn_blocking(move||research::optimize(&candles,&req.rules,&req.assumptions)).await.map_err(|e|err(e.to_string()))?.map_err(err)?;
    Ok(Json(result))
}
#[derive(Deserialize)]
struct StartAutomation{generation:u64,#[serde(flatten)] rules:research::Rules}
async fn start_automation(State(app):State<App>,headers:HeaderMap,Json(req):Json<StartAutomation>)->Result<Json<Automation>,ApiError>{
    guard(&headers)?;req.rules.validate().map_err(err)?;
    let _gate=app.execution.lock().await;
    let mut e=app.engine.lock().expect("engine lock");
    if e.automation.running{return Err(err("Automation already running"));}
    if !e.market.fresh()||e.market.generation!=req.generation{return Err(err("Choose a connected market"));}
    if e.account(e.market.selection.source).quantity(&e.market.selection.symbol)>Decimal::ZERO{return Err(err("Close the current market's manual paper position before starting automation"));}
    let closed=e.market.candles.iter().filter(|c|c.closed).count();
    if closed<req.rules.warmup(){return Err(err("Not enough closed candles"));}
    let last=e.market.candles.iter().rev().find(|c|c.closed).map(|c|c.time);
    e.automation=Automation{running:true,generation:req.generation,market:e.market.selection.symbol.clone(),rules:Some(req.rules),last_candle:last,executions:0,message:"Waiting for the next closed candle".into()};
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
            let Some(last)=e.market.candles.iter().rev().find(|c|c.closed).copied() else{continue};
            if e.automation.last_candle.is_some_and(|t|t>=last.time){continue;}
            e.automation.last_candle=Some(last.time);
            let rules=e.automation.rules.clone().expect("running strategy");
            let source=e.market.selection.source;let symbol=e.market.selection.symbol.clone();
            let acct=e.account(source);let position=acct.view().positions.get(&symbol).cloned();
            let quantity=position.as_ref().map(|p|p.quantity).unwrap_or_default();
            let signal=research::latest_signal(&e.market.candles,&rules);
            let pnl_pct=position.as_ref().and_then(|p|{
                use rust_decimal::prelude::ToPrimitive;
                let cost=p.cost.to_f64()?;let q=p.quantity.to_f64()?;
                (cost>0.0).then_some((last.close*q/cost-1.0)*100.0)
            }).unwrap_or(0.0);
            let protective=quantity>Decimal::ZERO&&((rules.stop_loss_pct>0.0&&pnl_pct<=-rules.stop_loss_pct)||(rules.take_profit_pct>0.0&&pnl_pct>=rules.take_profit_pct));
            let side=if quantity==Decimal::ZERO && signal==research::Signal::Enter {Side::Buy}
                else if quantity>Decimal::ZERO && (signal==research::Signal::Exit||protective){Side::Sell}
                else {e.automation.message="Evaluated closed candle; no order".into();continue;};
            let mut qty=acct.max_quantity(&symbol,side,&e.market.book);
            if side==Side::Buy {
                let fraction=Decimal::from_str(&format!("{:.6}",rules.allocation_pct/100.0)).unwrap_or(Decimal::ZERO);
                qty=(qty*fraction*Decimal::from(100_000_000_i64)).floor()/Decimal::from(100_000_000_i64);
            }
            match prepare_fill(&e,side,qty.normalize(),e.market.generation){
                Ok(candidate)=>candidate,
                Err(message)=>{e.automation.message=format!("Paper order skipped: {message}");continue;}
            }
        };
        let (source,account,fill)=candidate;
        let result=commit_fill(&app,source,account).await;
        let mut e=app.engine.lock().expect("engine lock");
        match result {
            Ok(())=>{e.automation.executions+=1;e.automation.message=format!("Simulated {:?} {} {}",fill.side,fill.quantity,fill.symbol);},
            Err(message)=>e.automation.stop(format!("Persistence error: {message}")),
        }
    }
}
async fn market_screener(State(app):State<App>)->Json<screener::View>{
    let mut cache=app.screener.lock().await;
    Json(cache.read(&app.client).await)
}
#[tokio::main]
async fn main() -> Result<(),Box<dyn std::error::Error>> {
    let selection=Selection::default();
    let store=storage::Store::open()?;
    let demo=store.load(Source::Demo).map_err(std::io::Error::other)?;
    let binance=store.load(Source::Binance).map_err(std::io::Error::other)?;
    println!("Paper data: {}",store.directory().display());
    let engine=Arc::new(Mutex::new(Engine::new(selection.clone(),demo,binance)));
    let(config,rx)=watch::channel((selection,1));
    let listener=tokio::net::TcpListener::bind("127.0.0.1:8765").await?;
    tokio::spawn(market::run(engine.clone(),rx));
    let state=App{engine,config,store,execution:Arc::new(AsyncMutex::new(())),
        screener:Arc::new(AsyncMutex::new(screener::Cache::default())),client:reqwest::Client::builder().timeout(std::time::Duration::from_secs(12)).build()?};
    tokio::spawn(automation_loop(state.clone()));
    let app=Router::new().route("/",get(index)).route("/style.css",get(css)).route("/app.js",get(js))
        .route("/api/state",get(snapshot)).route("/api/select",post(select_market))
        .route("/api/paper/orders",post(paper_order)).route("/api/paper/max",post(max_order))
        .route("/api/backtest",post(backtest)).route("/api/optimize",post(optimize))
        .route("/api/automation/start",post(start_automation)).route("/api/automation/stop",post(stop_automation))
        .route("/api/screener",get(market_screener))
        .layer(middleware::from_fn(loopback)).with_state(state);
    println!("Trading Terminal | http://127.0.0.1:8765 | paper trading only");
    axum::serve(listener,app).with_graceful_shutdown(async { let _=tokio::signal::ctrl_c().await; }).await?;
    Ok(())
}
