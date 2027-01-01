// Dependency-free component/DOM-contract tests; not a browser rendering test.
const {test}=require('node:test'), assert=require('node:assert/strict');
const vm=require('node:vm'),fs=require('node:fs'),path=require('node:path');
const web=path.join(__dirname,'../web'),html=fs.readFileSync(path.join(web,'index.html'),'utf8'),script=fs.readFileSync(path.join(web,'app.js'),'utf8');
const ids=new Set([...html.matchAll(/\bid="([^"]+)"/g)].map(m=>m[1]));
class Element {
  constructor(){this.textContent='';this.innerHTML='';this.value='';this.dataset={};this.style={};this.className='';this.hidden=false;this.disabled=false;this.clientWidth=600;this.listeners={};this.parentElement=this;this.width=0;this.height=0;this._classes=new Set();this.classList={toggle:(c,b)=>{if(b===undefined)b=!this._classes.has(c);b?this._classes.add(c):this._classes.delete(c);return b;}};}
  addEventListener(name,fn){this.listeners[name]=fn;}
  showModal(){this.open=true;}
  close(){this.open=false;}
  setPointerCapture(){}
  setAttribute(k,v){this[k]=v;}
  getBoundingClientRect(){return{width:700,height:350};}
  getContext(){return new Proxy({},{get:(o,k)=>o[k]??(()=>{}),set:(o,k,v)=>(o[k]=v,true)});}
}
function fixture(){
 const candles=Array.from({length:300},(_,i)=>({time:1700000000000+i*300000,open:100+i/10,close:100.1+i/10,high:101+i/10,low:99+i/10,volume:4+i%8,closed:i<299}));
 return {market:{generation:1,selection:{source:'binance',symbol:'BTCUSDT',interval:'5m'},candles,book:{bids:[{price:'129',quantity:'5'}],asks:[{price:'131',quantity:'5'}]},trades:[{time:1700000000000,price:'130',quantity:'0.5',sell:false}],status:'ready',detail:'Mock public spot',local_us:23,last_update_ms:1700000000000},fresh:true,book_age_ms:12,account:{equity:'10000',cash:'10000',realized:'0',fees:'0',positions:{},fills:[]},fee_bps:10,max_order_notional:2500};
}
function setup({seed=true,storage=new Map(),storageFailure=false}={}){
 const elements=Object.fromEntries([...ids].map(i=>[i,new Element()]));
 const queues=[];const calls=[];
 const document={getElementById:id=>{assert.ok(elements[id],'missing HTML id '+id);return elements[id];},querySelectorAll:()=>[]};
 const context=vm.createContext({document,window:{devicePixelRatio:1,localStorage:{getItem:k=>{if(storageFailure)throw Error('blocked');return storage.get(k)??null;},setItem:(k,v)=>{if(storageFailure)throw Error('blocked');storage.set(k,v);}}},ResizeObserver:class{observe(){}},requestAnimationFrame:fn=>fn(),setTimeout:()=>{},fetch:(url,options)=>{calls.push({url,options}); if(!queues.length)return new Promise(()=>{}); const r=queues.shift();return Promise.resolve({ok:r.ok??true,text:async()=>JSON.stringify(r.body)});},console});
 vm.runInContext(script,context);
 function run(js){return vm.runInContext(js,context);}
 context.data=fixture();if(seed)run('state=data;selected=data.market.selection;online=true;render();');
 return{elements,context,run,queues,calls,storage};
}
test('all literal element identifiers exist in the document',()=>{
 for(const m of script.matchAll(/\$\('([^']+)'\)/g))assert.ok(ids.has(m[1]),m[1]);
});
test('startup selects Binance public data before first snapshot',()=>{
 const {elements:e,run,calls}=setup({seed:false});
 assert.match(html,/<option value="binance" selected>/);
 assert.equal(e.source.value,'binance');
 assert.equal(run('selected.source'),'binance');
 assert.equal(e.accountMode.textContent,'BINANCE PAPER');
 assert.equal(e.submitOrder.disabled,true);
 assert.equal(calls.length,1);
 assert.equal(calls[0].url,'/api/state');
});
test('unavailable public feed never substitutes synthetic prices or enables orders',()=>{
 const {elements:e,run,calls}=setup();
 run("state.fresh=false;state.market.status='reconnecting';state.market.candles=[];state.market.book={bids:[],asks:[]};state.market.trades=[];render();");
 assert.equal(e.source.value,'binance');
 assert.match(e.status.textContent,/Binance reconnecting/);
 assert.equal(e.price.textContent,'—');
 assert.equal(e.submitOrder.disabled,true);
 assert.equal(e.orderStatus.textContent,'Awaiting fresh market data');
 assert.equal(calls.filter(c=>c.url==='/api/select').length,0);
});
test('synthetic mode must be explicitly selected and then can return to Binance',async()=>{
 const {elements:e,run,queues,calls}=setup();
 queues.push({body:{generation:2}});
 await run("changeSelection({source:'demo'})");
 assert.equal(e.source.value,'demo');
 assert.match(e.sourceDescription.textContent,/Synthetic/);
 assert.equal(e.accountMode.textContent,'DEMO ACCOUNT');
 assert.equal(JSON.parse(calls.at(-1).options.body).source,'demo');
 queues.push({body:{generation:3}});
 await run("changeSelection({source:'binance'})");
 assert.equal(e.source.value,'binance');
 assert.equal(e.accountMode.textContent,'BINANCE PAPER');
 assert.equal(JSON.parse(calls.at(-1).options.body).source,'binance');
 assert.equal(e.submitOrder.disabled,true);
});
test('market rendering, chart controls, and estimates',()=>{
 const {elements:e,run}=setup();
 assert.equal(e.symbolTitle.textContent,'BTC');assert.equal(e.price.textContent,'130.00');
 assert.equal(e.submitOrder.disabled,false);assert.match(e.asks.innerHTML,/131.00/);
 e.quantity.value='2';run('estimate()');assert.equal(e.estimated.textContent,'262.00 USDT');
 e.sellSide.listeners.click();assert.equal(e.estimated.textContent,'258.00 USDT');assert.equal(e.submitOrder.textContent,'Simulate sell');
 e.chartType.listeners.click();assert.equal(e.chartType.textContent,'Line');
 e.emaToggle.listeners.click();assert.equal(e.emaToggle['aria-pressed'],'true');
 run('state.fresh=false;render()');assert.equal(e.submitOrder.disabled,true);
});
test('selection clears old market and accepts a new generation',async()=>{
 const{elements:e,run,queues,calls}=setup();queues.push({body:{generation:2}});
 await run("changeSelection({symbol:'ETHUSDT'})");
 assert.equal(e.symbolTitle.textContent,'ETH');assert.equal(e.price.textContent,'—');assert.equal(e.submitOrder.disabled,true);
 assert.equal(JSON.parse(calls.at(-1).options.body).symbol,'ETHUSDT');assert.equal(run('targetGeneration'),2);
});
test('paper order request and error feedback',async()=>{
 const{elements:e,queues,calls}=setup();e.quantity.value='.1';
 queues.push({body:{id:1,symbol:'BTCUSDT',price:'131',quantity:'0.1'}});
 await e.orderForm.listeners.submit({preventDefault(){}});
 assert.match(e.orderStatus.textContent,/Filled 0.1 BTC/);
 assert.equal(JSON.parse(calls.at(-1).options.body).generation,1);
 queues.push({ok:false,body:{error:'Insufficient visible liquidity'}});
 await e.orderForm.listeners.submit({preventDefault(){}});
 assert.equal(e.orderStatus.textContent,'Insufficient visible liquidity');
});
test('backtest configuration reaches endpoint and renders result',async()=>{
 const{elements:e,queues,calls}=setup();e.fast.value='10';e.slow.value='30';e.capital.value='10000';e.feeBps.value='10';e.slippageBps.value='5';
 queues.push({body:{bars:100,final_equity:10234,net_return_pct:2.34,benchmark_pct:1.1,max_drawdown_pct:2,fees:12,trades:2,completed_trades:1,win_rate_pct:100,curve:[{time:1700000000000,equity:10000,benchmark:10000},{time:1700000300000,equity:10234,benchmark:10110}]}});
 await e.researchForm.listeners.submit({preventDefault(){}});
 assert.match(e.researchMetrics.innerHTML,/10,234.00 USDT/);assert.match(e.researchStatus.textContent,/100 closed bars/);
 assert.equal(JSON.parse(calls.at(-1).options.body).slippage_bps,5);
});
test('sizing uses the server-quantized size on both sides and opts in to the execution cap',async()=>{
 const {elements:e,run,calls,queues}=setup();
 queues.push({body:{quantity:'0.34257123'}});
 await e.maxQuantity.listeners.click();
 assert.equal(e.quantity.value,'0.34257123');
 assert.equal(calls.at(-1).url,'/api/paper/max');
 queues.push({body:{symbol:'BTCUSDT',quantity:'0.34',price:'131'}});
 await e.orderForm.listeners.submit({preventDefault(){}});
 assert.equal(JSON.parse(calls.at(-1).options.body).use_max,true);
 assert.match(e.orderStatus.textContent,/Filled 0.34 BTC/);
 e.sellSide.listeners.click();queues.push({body:{quantity:'0.085'}});
 await run('sizeOrder(25)');
 assert.equal(e.quantity.value,'0.085');
 assert.equal(JSON.parse(calls.at(-1).options.body).percent,25);
 assert.equal(JSON.parse(calls.at(-1).options.body).side,'sell');
 e.quantity.value='0.01';e.quantity.listeners.input();
 assert.equal(run('maxInput'),null);
});
test('a late sizing reply cannot overwrite manual edits or the opposite side',async()=>{
 const {elements:e,queues}=setup();
 queues.push({body:{quantity:'2'}});
 let pending=e.maxQuantity.listeners.click();e.quantity.value='0.254';e.quantity.listeners.input();await pending;
 assert.equal(e.quantity.value,'0.254');
 queues.push({body:{quantity:'3'}});
 pending=e.maxQuantity.listeners.click();e.sellSide.listeners.click();await pending;
 assert.equal(e.quantity.value,'0.254');
});
test('cached candles and fills are reused only for a matching generation and revision',()=>{
 const {run}=setup();
 run('data.market.history_revision=12;data.account.fills=[{id:7}];');
 assert.equal(run('mergeSnapshot(data,{tail:true,same_fills:true,account:{},market:{generation:1,history_revision:12,candles:[{time:data.market.candles.at(-1).time,close:987}]}}).market.candles.length'),300);
 assert.equal(run('mergeSnapshot(data,{same_fills:true,account:{},market:{generation:1}}).account.fills[0].id'),7);
 assert.throws(()=>run('mergeSnapshot(data,{tail:true,market:{generation:2}})'),/cache expired/);
 assert.throws(()=>run('mergeSnapshot(data,{tail:true,market:{generation:1,history_revision:13}})'),/history changed/);
});
test('historical replay, active strategy and stale feeds each block manual sizing',()=>{
 const {elements:e,run}=setup();
 e.replayToggle.listeners.click();assert.equal(e.submitOrder.disabled,true);assert.equal(e.maxQuantity.disabled,true);
 assert.match(e.priceMove.textContent,/Replay/);
 e.replayStep.listeners.click();assert.equal(run('replay.index'),61);
 e.replayToggle.listeners.click();assert.equal(e.submitOrder.disabled,false);
 run("state.automation={running:true,market:'BTCUSDT',message:'Paper only'};render();");
 assert.equal(e.autoBanner.hidden,false);assert.equal(e.maxQuantity.disabled,true);assert.equal(e.quickStop.disabled,false);
 run("state.automation.running=false;state.fresh=false;render();");
 assert.equal(e.autoBanner.hidden,true);assert.equal(e.maxQuantity.disabled,true);
});
test('screener does not inject cached public rows into demo mode',()=>{
 const {elements:e,run}=setup();
 run("screenData={updated_ms:1,rows:[{symbol:'BTCUSDT',lastPrice:'95000',priceChangePercent:'2',highPrice:'96000',lowPrice:'92000',quoteVolume:'1000'}]};renderControls();");
 assert.match(e.watchlist.innerHTML,/95,000/);
 run("selected.source='demo';renderControls();");
 assert.doesNotMatch(e.watchlist.innerHTML,/95,000/);
 assert.equal(run("priceFmt('0.00000001')"),'0.00000001');
});

// Measures JS preparation only. The stub DOM does not measure layout, GPU or display time.
if(process.env.TERMINAL_UI_BENCH==='1')test('mock market redraw benchmark',()=>{
 const {run}=setup();
 run(`state.market.candles=Array.from({length:1000},(_,i)=>({...state.market.candles[i%300],time:i*60000}));
      for(const side of ['bids','asks'])state.market.book[side]=Array(20).fill(state.market.book[side][0]);`);
 const samples=[];
 for(let i=0;i<240;i++){
   const t=performance.now();run('render()');
   if(i>=40)samples.push(performance.now()-t);
 }
 samples.sort((a,b)=>a-b);
 console.log('JS mock DOM 1000 candles, 40 levels, n=200, p50 / p95 (ms)',samples[99],samples[189]);
});
test('strategy errors survive a refresh and the stop control is usable from Markets',async()=>{
 const {elements:e,run,queues,calls}=setup();
 e.autoFast.value='10';e.autoSlow.value='30';e.lossLimit.value='100';
 run("showPage('automation')");
 queues.push({ok:false,body:{error:'Close existing position'}});
 await e.autoForm.listeners.submit({preventDefault(){}});
 run('render()');assert.equal(e.autoError.textContent,'Close existing position');
 queues.push({body:{running:true,market:'BTCUSDT',message:'Waiting'}});
 await e.autoForm.listeners.submit({preventDefault(){}});
 assert.equal(e.autoError.textContent,'');
 assert.equal(JSON.parse(calls.at(-1).options.body).loss_limit,'100');
 run("showPage('market')");assert.equal(e.quickStop.disabled,false);
 queues.push({body:{running:false,message:'Stopped'}});
 await e.quickStop.listeners.click();assert.equal(calls.at(-1).url,'/api/automation/stop');
 assert.equal(e.submitOrder.disabled,false);assert.equal(e.autoBanner.hidden,true);
});
test('optimizer uses the unseen part of the series for performance and export',async()=>{
 const {elements:e,run,queues,calls}=setup();
 const selected={fast:5,slow:20};
 const holdout={bars:90,final_equity:9012.34,net_return_pct:-9.88,benchmark_pct:2,max_drawdown_pct:11,completed_trades:3,win_rate_pct:33,trades:6,fees:10,curve:[],fills:[]};
 queues.push({body:{selected,holdout,train_bars:210,holdout_bars:90,trials:[{...selected,train_return_pct:88,train_drawdown_pct:3}]}});
 await run('runResearch(true)');
 assert.equal(calls.at(-1).url,'/api/optimize');assert.match(e.researchMetrics.innerHTML,/9,012.34 USDT/);
 assert.match(e.optimizerResults.innerHTML,/88.00%/);assert.equal(e.exportResults.disabled,false);
});

test('limit sizes by entered price, displays reservations, submits and cancels',async()=>{
 const {elements:e,run,queues,calls}=setup();
 run("state.market.instrument={limit:{quantity_step:'0.01',price_tick:'0.01',min_notional:'5',max_quantity:'100'}};state.account.available_cash='9000';");
 run("pickOrderType('limit')");
 assert.equal(e.submitOrder.disabled,true);assert.equal(e.availableAmount.textContent,'9,000');
 e.limitPrice.value='100';e.limitPrice.listeners.input();assert.equal(e.submitOrder.disabled,false);
 queues.push({body:{quantity:'1.25'}});
 await e.maxQuantity.listeners.click();
 assert.equal(JSON.parse(calls.at(-1).options.body).limit_price,'100');
 assert.equal(e.quantity.value,'1.25');assert.equal(e.orderTotal.textContent,'125.13 USDT');
 queues.push({body:{id:41,quantity:'1.25',remaining:'1.25',price:'100'}});
 await e.orderForm.listeners.submit({preventDefault(){}});
 assert.equal(calls.at(-1).url,'/api/paper/limit');
 run("state.account.open_orders=[{id:41,symbol:'ETHUSDT',side:'buy',quantity:'1.25',remaining:'0.5',price:'100'}];render();");
 assert.match(e.openOrders.innerHTML,/Paused/);assert.match(e.openOrders.innerHTML,/0.75/);assert.equal(e.startAuto.disabled,true);
 queues.push({body:{id:41}});
 await e.openOrders.listeners.click({target:{closest:()=>({dataset:{cancelId:'41'}})}});
 assert.equal(calls.at(-1).url,'/api/paper/cancel');
 assert.equal(JSON.parse(calls.at(-1).options.body).id,41);
});

test('background feed status shows live held marks, working resting orders and queued reserves',()=>{
 const {elements:e,run}=setup();
 run(`state.account.available_cash='8000';state.account.positions={ETHUSDT:{quantity:'1',cost:'100',mark:'101',mark_time:Date.now()},SOLUSDT:{quantity:'1',cost:'20',mark:'19',mark_time:Date.now()}};
 state.account.open_orders=[{id:7,symbol:'ETHUSDT',side:'buy',quantity:'2',remaining:'1',price:'99'},{id:8,symbol:'SOLUSDT',side:'buy',quantity:'1',remaining:'1',price:'18'}];
 state.tracking={BTCUSDT:{status:'live',background:false,limit_ready:true},ETHUSDT:{status:'live',background:true,limit_ready:true},SOLUSDT:{status:'queued',background:true,limit_ready:false}};render();`);
 assert.equal(e.cash.textContent,'8,000.00');assert.match(e.markCoverage.textContent,/1\/2 positions live/);
 assert.match(e.positions.innerHTML,/101.00 · live/);assert.match(e.positions.innerHTML,/19.00 · last/);
 assert.match(e.openOrders.innerHTML,/Working · background/);assert.match(e.openOrders.innerHTML,/Queued/);
 run("state.tracking.ETHUSDT.status='stale';state.tracking.ETHUSDT.limit_ready=false;render()");
 assert.match(e.openOrders.innerHTML,/Stale/);assert.match(e.markCoverage.textContent,/0\/2 positions live/);
});

test('sell-only protective orders share sizing and cancellation; trailing trigger status is visible',async()=>{
 const {elements:e,run,queues,calls}=setup();
 run("state.market.instrument={quantity_step:'0.01',price_tick:'0.01',min_notional:'5',max_quantity:'100'};state.account.available_assets={BTCUSDT:'2'};pickOrderType('stop_loss')");
 assert.equal(e.buySide.disabled,true);assert.equal(e.submitOrder.disabled,true);assert.equal(e.sellSide['aria-pressed'],'true');
 e.limitPrice.value='130';e.limitPrice.listeners.input();assert.equal(e.submitOrder.disabled,true);
 e.limitPrice.value='120';e.limitPrice.listeners.input();assert.equal(e.submitOrder.disabled,false);
 queues.push({body:{quantity:'1'}});
 await e.maxQuantity.listeners.click();
 assert.equal(JSON.parse(calls.at(-1).options.body).protective,true);
 assert.equal(e.orderTotal.textContent,'1 BTC');
 queues.push({body:{id:50}});
 await e.orderForm.listeners.submit({preventDefault(){}});
 assert.equal(calls.at(-1).url,'/api/paper/protection');
 assert.deepEqual(JSON.parse(calls.at(-1).options.body),{side:'sell',kind:'stop_loss',quantity:'1',value:'120',use_max:true,generation:1});
 run("pickOrderType('trailing_stop')");
 assert.equal(e.limitPrice.step,'0.01');assert.equal(e.limitPrice.max,'99.99');
 e.limitPrice.value='100';e.limitPrice.listeners.input();assert.equal(e.submitOrder.disabled,true);
 e.limitPrice.value='2.5';e.limitPrice.listeners.input();assert.equal(e.submitOrder.disabled,false);
 run("state.account.open_orders=[{id:50,symbol:'ETHUSDT',side:'sell',quantity:'1',remaining:'0.5',price:'117',protection:{kind:'trailing_stop',percent:'2.5',peak:'120',triggered:true}}];state.tracking={ETHUSDT:{status:'live',background:true,market_ready:true,limit_ready:false}};render()");
 assert.match(e.openOrders.innerHTML,/Trailing 2.5%/);assert.match(e.openOrders.innerHTML,/Peak 120/);assert.match(e.openOrders.innerHTML,/Triggered · awaiting fill · background/);
 run("state.tracking.ETHUSDT.status='stale';render()");
 assert.match(e.openOrders.innerHTML,/Stale · triggered/);
 run("pickOrderType('market')");assert.equal(e.buySide.disabled,false);assert.equal(e.limitPriceRow.hidden,true);
});

test('portfolio metrics and quality-aware history are independent of the chart',async()=>{
 const {elements:e,run,queues,calls}=setup();
 run("state.initial_cash=10000;state.account={equity:'10100',cash:'9000',available_cash:'8900',realized:'20',fees:'1',positions:{BTCUSDT:{quantity:'10',cost:'1020',mark:'110'}},fills:[]};state.tracking={BTCUSDT:{status:'live'}};page='performance';render()");
 assert.match(e.performanceCurrent.innerHTML,/10,100.00 USDT/);
 assert.match(e.performanceCurrent.innerHTML,/\+100.00 USDT/);
 assert.match(e.performanceCurrent.innerHTML,/\+1.00%/);
 assert.match(e.performanceCurrent.innerHTML,/8,900.00 USDT available/);
 assert.match(e.performanceCoverage.textContent,/1\/1 held assets fully marked/);
 assert.match(e.performancePositions.innerHTML,/BTCUSDT/);
 const t=1700000000000, points=[{time:t,equity:'10000',positions:1,live_positions:1,gap_before:true},{time:t+10000,equity:'10010',positions:1,live_positions:0,gap_before:true}];
 queues.push({body:{source:'binance',range:'24h',points,latest:points.at(-1),samples:2,complete_samples:1,period_return_pct:null,max_drawdown_pct:null,saved_at:t,first_complete_ms:t,last_complete_ms:t}});
 await run('loadPerformance(true)');
 assert.equal(calls.at(-1).url,'/api/portfolio?source=binance&range=24h');
 assert.equal(e.performanceReturn.textContent,'—');assert.equal(e.performanceSamples.textContent,'1 / 2');
 assert.match(e.performanceReadout.textContent,/Incomplete marks/);
 assert.equal(e.exportEquity.disabled,false);
 run("state.tracking.BTCUSDT.status='stale';renderPerformanceCurrent()");
 assert.match(e.performanceCoverage.textContent,/equity includes stale marks/);
});
test('history requests are range and source fenced; empty history is not invented',async()=>{
 const {elements:e,run,queues,calls}=setup();
 run("page='performance'");
 const t=1700000000000;
 queues.push({body:{source:'binance',range:'24h',points:[{time:t,equity:'10000',positions:0,live_positions:0}],samples:1,complete_samples:1,latest:{time:t,equity:'10000',positions:0,live_positions:0}}});
 await run('loadPerformance(true)');
 queues.push({body:{source:'binance',range:'7d',points:[],samples:0,complete_samples:0,latest:null}});
 run("choosePerformanceRange('7d')");
 await new Promise(r=>setImmediate(r));
 assert.equal(calls.at(-1).url,'/api/portfolio?source=binance&range=7d');
 assert.equal(e.performanceEmpty.hidden,false);assert.equal(e.exportEquity.disabled,true);
 queues.push({body:{source:'binance',range:'7d',points:[{time:t,equity:'10000',positions:0,live_positions:0}],samples:1,complete_samples:1}});
 const pending=run('loadPerformance(true)');
 run("selected={...selected,source:'demo'};resetPerformance()");
 await pending;
 assert.equal(run('performanceData'),null);assert.equal(e.performanceSamples.textContent,'—');
});

test('a shared-engine source change immediately invalidates portfolio history',async()=>{
 const {elements:e,run,context,queues}=setup();
 const t=1700000000000;
 context.history={source:'binance',range:'24h',points:[{time:t,equity:'10000',positions:0,live_positions:0}],samples:1,complete_samples:1};
 run("page='performance';performanceData=history;renderPerformanceHistory()");
 assert.equal(e.performanceSamples.textContent,'1 / 1');
 const next=fixture();next.market.generation=2;next.market.selection.source='demo';
 queues.push({body:next},{body:{source:'demo',range:'24h',points:[],samples:0,complete_samples:0}});
 await run('poll()');
 await new Promise(r=>setImmediate(r));
 assert.equal(e.performanceAccount.textContent,'DEMO ACCOUNT');
 assert.equal(e.performanceSamples.textContent,'0 / 0');
 assert.equal(e.performanceEmpty.hidden,false);
});

test('history download and cancel are generation scoped, with explicit research lookback',async()=>{
 const {elements:e,run,queues,calls}=setup();
 run("state.market.history_total=2000;state.market.research_bars=1000;render()");
 assert.match(e.historyCoverage.textContent,/1,000 continuous \/ 2,000 cached/);
 e.historyTarget.value='25000';
 queues.push({body:{phase:'queued',message:'Queued',pages:0,received:0}});
 await e.historyDownload.listeners.click();
 assert.deepEqual(JSON.parse(calls.at(-1).options.body),{generation:1,target:25000});
 assert.equal(e.historyCancel.disabled,false);
 queues.push({body:{phase:'cancelled',message:'Cancelled',pages:0,received:0}});
 await e.historyCancel.listeners.click();
 assert.equal(calls.at(-1).url,'/api/history/cancel');
 assert.equal(e.historyCancel.disabled,true);
 e.researchLookback.value='5000';assert.equal(run('researchParams().lookback_bars'),5000);
 run("state.market.selection.source='demo';render()");
 assert.equal(e.historyDownload.disabled,true);
});

test('archive pages are read only and late responses cannot replace the live chart',async()=>{
 const {elements:e,run,queues,calls}=setup();
 const m=fixture().market,bars=m.candles.filter(c=>c.closed).slice(-100);
 const page={generation:1,selection:m.selection,bars,has_older:true,has_newer:false,gap_before:true,gap_after:false};
 queues.push({body:page});await run('loadArchive()');
 assert.equal(e.historyToggle['aria-pressed'],'true');
 assert.equal(e.submitOrder.disabled,true);
 assert.equal(e.archiveOlder.disabled,false);
 assert.match(e.archiveLabel.textContent,/gap beside this segment/);
 queues.push({body:{...page,bars:m.candles.slice(0,100),has_older:false,has_newer:true}});
 await run("loadArchive('older')");
 assert.equal(calls.at(-1).url,'/api/history/page?generation=1&before='+bars[0].time);
 assert.equal(e.archiveNewer.disabled,false);
 e.archiveLive.listeners.click();
 assert.equal(e.submitOrder.disabled,false);assert.equal(e.archiveTools.hidden,true);
 queues.push({body:page});const pending=run('loadArchive()');run('exitArchive()');await pending;
 assert.equal(run('archivePage'),null);
});

test('configurable SMA, EMA, Bollinger, MACD, RSI and Wilder ATR have deterministic warmup and values',()=>{
 const {run}=setup();
 const numbers=JSON.parse(run("JSON.stringify((()=>{const c=[1,2,3,4,5].map(close=>({close}));return {sma:sma(c,3),ema:ema(c,2),bb:bollinger(c,2,2),macd:macd(c,2,3,2),rsi:rsi(c,2),atr:atr([{high:10,low:8,close:9},{high:15,low:14,close:14},{high:14,low:12,close:12},{high:13,low:10,close:11}],2)}})())"));
 assert.deepEqual(numbers.sma,[null,null,2,3,4]);
 assert.deepEqual(numbers.ema.map(n=>n==null?null:Math.round(n*10)/10),[null,1.5,2.5,3.5,4.5]);
 assert.deepEqual(numbers.bb.upper,[null,2.5,3.5,4.5,5.5]);
 assert.deepEqual(numbers.bb.lower,[null,.5,1.5,2.5,3.5]);
 assert.deepEqual(numbers.macd.main.map(n=>n==null?null:Math.round(n*10)/10),[null,null,.5,.5,.5]);
 assert.deepEqual(numbers.macd.signal.map(n=>n==null?null:Math.round(n*10)/10),[null,null,null,.5,.5]);
 assert.deepEqual(numbers.rsi,[null,null,100,100,100]);
 assert.deepEqual(numbers.atr,[null,4,3,3]);
});

test('indicator settings validate, save layouts and restore after reload without changing strategy or source',()=>{
 const {elements:e,run,storage}=setup();
 e.openChartSettings.listeners.click();assert.equal(e.chartSettings.open,true);
 e.smaPeriod.value='33';e.atrPeriod.value='21';e.macdFast.value='30';
 e.indicatorForm.listeners.submit({preventDefault(){}});
 assert.match(e.indicatorStatus.textContent,/less than slow/);assert.equal(run('periods.smaPeriod'),20);
 e.macdFast.value='8';e.indicatorForm.listeners.submit({preventDefault(){}});
 assert.equal(run('periods.smaPeriod'),33);assert.equal(e.smaToggle.textContent,'SMA 33');
 assert.equal(e.atrToggle.textContent,'ATR 21');
 e.atrToggle.listeners.click();e.chartType.listeners.click();run('visibleCount=175');
 e.layoutName.value='Trend view';e.saveLayout.listeners.click();
 assert.equal(run('workspace.layouts.length'),1);assert.match(e.layoutSelect.innerHTML,/Trend view/);
 e.resetStudies.listeners.click();assert.equal(run('periods.smaPeriod'),20);assert.equal(run('chartMode'),'candles');
 e.loadLayout.listeners.click();assert.equal(run('periods.smaPeriod'),33);assert.equal(run('visibleCount'),175);assert.equal(run('oscMode'),'atr');
 const next=setup({storage});
 assert.equal(next.elements.chartType.textContent,'Line');assert.equal(next.elements.smaToggle.textContent,'SMA 33');
 assert.equal(next.elements.atrToggle['aria-pressed'],'true');
 assert.equal(next.run('selected.source'),'binance');assert.equal(next.calls.filter(c=>c.url==='/api/select').length,0);
 assert.equal(next.run('workspace.layouts.length'),1);
});

test('local storage corruption, bounds and write errors are isolated from the trading engine',()=>{
 const storage=new Map([['trading-terminal.workspace.v1','{bad json']]);
 const {elements:e,run}=setup({storage});assert.match(e.workspaceWarning.textContent,/invalid/);assert.equal(e.submitOrder.disabled,false);
 run("workspace=normalizeWorkspace({version:1,current:{mode:'unknown',zoom:999999,periods:{smaPeriod:0,macdFast:100,macdSlow:2}},watch:{binance:['BTCUSDT','BTCUSDT','<bad>',...Array.from({length:40},(_,i)=>'T'+i+'USDT')],demo:['ETHUSDT','DOGEUSDT']},layouts:Array.from({length:12},(_,i)=>({name:'Layout '+i})),drawings:{'binance:BTCUSDT:5m':Array.from({length:40},(_,i)=>({kind:'level',price:i+1})),'demo:DOGEUSDT:5m':[{kind:'level',price:1}]}})");
 assert.equal(run('workspace.current.mode'),'candles');assert.equal(run('workspace.current.zoom'),110);assert.equal(run('workspace.current.periods.macdFast'),12);
 assert.equal(run('workspace.watch.binance.length'),24);assert.equal(run('workspace.watch.demo.length'),1);
 assert.equal(run('workspace.layouts.length'),6);assert.equal(run("workspace.drawings['binance:BTCUSDT:5m'].length"),24);
 assert.equal(run("Object.keys(workspace.drawings).length"),1);
 const blocked=setup({storageFailure:true});blocked.elements.chartType.listeners.click();
 assert.equal(blocked.elements.chartType.textContent,'Line');assert.match(blocked.elements.workspaceWarning.textContent,/Could not save/);
 assert.equal(blocked.elements.submitOrder.disabled,false);
});

test('watchlist pinning is source-separated and persistent; selecting an unpinned market is temporary',()=>{
 const {elements:e,run,storage,calls}=setup();
 e.watchPin.listeners.click();assert.equal(e.watchPin.textContent,'Pin');assert.match(e.watchlist.innerHTML,/Selected · not pinned/);
 run("selected={...selected,symbol:'DOGEUSDT'};renderControls()");
 assert.match(e.watchlist.innerHTML,/DOGEUSDT/);assert.equal(e.watchPin.textContent,'Pin');
 e.watchPin.listeners.click();assert.equal(e.watchPin.textContent,'Unpin');
 run("selected={source:'demo',symbol:'BTCUSDT',interval:'5m'};renderControls()");
 assert.doesNotMatch(e.watchlist.innerHTML,/DOGEUSDT/);assert.equal(e.watchPin.textContent,'Unpin');
 assert.equal(calls.filter(c=>c.url==='/api/select').length,0);
 const next=setup({storage});
 assert.match(next.elements.watchlist.innerHTML,/DOGEUSDT/);
 assert.equal(next.elements.watchPin.textContent,'Pin');
});

test('drawings store timestamp/price anchors, are scoped by source pair interval, and stay hidden during replay',()=>{
 const {elements:e,run,storage}=setup();
 e.drawTool.value='trend';e.drawTool.listeners.change();
 assert.equal(run("addAtChartPoint({x:axis.left+axis.step*2.5,y:(axis.top+axis.bottom)/2})"),true);
 assert.equal(run('savedDrawings().length'),0);
 assert.equal(run("addAtChartPoint({x:axis.left+axis.step*2.5,y:axis.top+20})"),false);
 assert.match(run('drawingMessage'),/different candle/);
 assert.equal(run("addAtChartPoint({x:axis.left+axis.step*5.5,y:axis.top+30})"),true);
 assert.equal(run('savedDrawings()[0].kind'),'trend');assert.ok(run('savedDrawings()[0].b.time>savedDrawings()[0].a.time'));
 e.drawTool.value='fib';e.drawTool.listeners.change();
 assert.equal(run("addAtChartPoint({x:axis.left+axis.step*3.5,y:axis.top+20})"),true);
 assert.equal(run("addAtChartPoint({x:axis.left+axis.step*7.5,y:axis.top+40})"),true);
 e.drawTool.value='level';e.drawTool.listeners.change();assert.equal(run("addAtChartPoint({x:axis.left+axis.step*5.5,y:axis.top+20})"),true);
 assert.equal(run('savedDrawings().length'),3);
 run("selected={...selected,interval:'15m'};draw();");assert.equal(run('savedDrawings().length'),0);
 run("selected={source:'demo',symbol:'BTCUSDT',interval:'5m'};draw();");assert.equal(run('savedDrawings().length'),0);
 run("selected={source:'binance',symbol:'BTCUSDT',interval:'5m'};draw();");assert.equal(run('savedDrawings().length'),3);
 e.replayToggle.listeners.click();assert.equal(e.drawTool.disabled,true);assert.equal(e.undoDrawing.hidden,true);
 assert.equal(run("addAtChartPoint({x:axis.left+axis.step,y:axis.top+20})"),false);
 assert.equal(run('savedDrawings().length'),3);e.replayToggle.listeners.click();
 const next=setup({storage});assert.equal(next.run('savedDrawings().length'),3);
 next.elements.undoDrawing.listeners.click();assert.equal(next.run('savedDrawings().length'),2);
 next.elements.clearLevels.listeners.click();assert.equal(next.run('savedDrawings().length'),0);
});
