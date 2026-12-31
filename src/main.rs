mod market;
mod paper;
mod research;

use axum::{extract::{State, Request}, http::{header, HeaderMap, StatusCode}, middleware::{self,Next},
    response::{Html, IntoResponse, Response}, routing::{get,post}, Json, Router};
use market::{Market,Selection,Shared,Source};
use paper::{Account,Side};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{json,Value};
use std::{sync::{Arc,Mutex}, str::FromStr};
use tokio::sync::watch;

pub struct Engine { market:Market, demo:Account, binance:Account }
impl Engine {
    fn new(sel:Selection)->Self { Self {market:Market::new(sel,1), demo:Account::default(),binance:Account::default()} }
    fn account_mut(&mut self,source:Source)->&mut Account { match source {Source::Demo=>&mut self.demo,Source::Binance=>&mut self.binance} }
    fn account(&self,source:Source)->&Account { match source {Source::Demo=>&self.demo,Source::Binance=>&self.binance} }
}
#[derive(Clone)]
struct App { engine:Shared, config:watch::Sender<(Selection,u64)> }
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
    let (m,account)={
        let e=app.engine.lock().expect("engine lock");
        (e.market.clone(), e.account(e.market.selection.source).view())
    };
    let age=m.last_book.map(|t|t.elapsed().as_millis() as u64);
    let fresh=m.fresh();
    Json(json!({"market":m,"fresh":fresh,"book_age_ms":age,"account":account,
        "symbols":market::SYMBOLS,"intervals":market::INTERVALS,"fee_bps":paper::FEE_BPS,"max_order_notional":paper::MAX_ORDER_NOTIONAL}))
}
async fn select_market(State(app):State<App>,headers:HeaderMap,Json(sel):Json<Selection>)->Result<Json<Value>,ApiError> {
    guard(&headers)?;
    if !sel.valid() { return Err(err("Unsupported symbol or interval")); }
    let mut e=app.engine.lock().expect("engine lock");
    if e.market.selection==sel { return Ok(Json(json!({"generation":e.market.generation}))); }
    let generation=e.market.generation+1;
    e.market=Market::new(sel.clone(),generation);
    app.config.send_replace((sel,generation));
    Ok(Json(json!({"generation":generation})))
}
#[derive(Deserialize)]
struct Order { side:Side, quantity:String, generation:u64 }
async fn paper_order(State(app):State<App>,headers:HeaderMap,Json(order):Json<Order>)->Result<Json<paper::Fill>,ApiError> {
    guard(&headers)?;
    let qty=Decimal::from_str(&order.quantity).map_err(|_|err("Enter a decimal quantity"))?;
    let mut e=app.engine.lock().expect("engine lock");
    if e.market.generation!=order.generation { return Err(err("Market selection changed; review the order again")); }
    if !e.market.fresh() { return Err(err("Order book is stale or disconnected")); }
    let source=e.market.selection.source; let symbol=e.market.selection.symbol.clone();
    let book=e.market.book.clone();
    let key=(e.market.generation,e.market.last_book_id.ok_or_else(||err("No order book"))?);
    let fill=e.account_mut(source).execute(&symbol,order.side,qty,&book,key).map_err(err)?;
    Ok(Json(fill))
}
#[derive(Deserialize)]
struct Backtest { generation:u64, fast:usize, slow:usize, capital:f64, fee_bps:f64, slippage_bps:f64 }
async fn backtest(State(app):State<App>,headers:HeaderMap,Json(req):Json<Backtest>)->Result<Json<research::Report>,ApiError> {
    guard(&headers)?;
    let candles={
        let e=app.engine.lock().expect("engine lock");
        if e.market.generation!=req.generation {return Err(err("Selection changed; run again"));}
        e.market.candles.clone()
    };
    // Release the market lock before research calculations.
    Ok(Json(research::backtest(&candles,req.fast,req.slow,req.capital,req.fee_bps,req.slippage_bps).map_err(err)?))
}
#[tokio::main]
async fn main() -> Result<(),Box<dyn std::error::Error>> {
    let selection=Selection::default();
    let engine=Arc::new(Mutex::new(Engine::new(selection.clone())));
    let(config,rx)=watch::channel((selection,1));
    let listener=tokio::net::TcpListener::bind("127.0.0.1:8765").await?;
    tokio::spawn(market::run(engine.clone(),rx));
    let app=Router::new().route("/",get(index)).route("/style.css",get(css)).route("/app.js",get(js))
        .route("/api/state",get(snapshot)).route("/api/select",post(select_market))
        .route("/api/paper/orders",post(paper_order)).route("/api/backtest",post(backtest))
        .layer(middleware::from_fn(loopback)).with_state(App{engine,config});
    println!("Trading Terminal | http://127.0.0.1:8765 | paper trading only");
    axum::serve(listener,app).with_graceful_shutdown(async { let _=tokio::signal::ctrl_c().await; }).await?;
    Ok(())
}
