// Dependency-free component/DOM-contract tests; not a browser rendering test.
const {test}=require('node:test'), assert=require('node:assert/strict');
const vm=require('node:vm'),fs=require('node:fs'),path=require('node:path');
const web=path.join(__dirname,'../web'),html=fs.readFileSync(path.join(web,'index.html'),'utf8'),script=fs.readFileSync(path.join(web,'app.js'),'utf8');
const ids=new Set([...html.matchAll(/\bid="([^"]+)"/g)].map(m=>m[1]));
class Element {
  constructor(){this.textContent='';this.innerHTML='';this.value='';this.dataset={};this.style={};this.className='';this.hidden=false;this.disabled=false;this.clientWidth=600;this.listeners={};this.parentElement=this;this.width=0;this.height=0;this._classes=new Set();this.classList={toggle:(c,b)=>{if(b===undefined)b=!this._classes.has(c);b?this._classes.add(c):this._classes.delete(c);return b;}};}
  addEventListener(name,fn){this.listeners[name]=fn;}
  setAttribute(k,v){this[k]=v;}
  getBoundingClientRect(){return{width:700,height:350};}
  getContext(){return new Proxy({},{get:(o,k)=>o[k]??(()=>{}),set:(o,k,v)=>(o[k]=v,true)});}
}
function fixture(){
 const candles=Array.from({length:300},(_,i)=>({time:1700000000000+i*300000,open:100+i/10,close:100.1+i/10,high:101+i/10,low:99+i/10,volume:4+i%8,closed:i<299}));
 return {market:{generation:1,selection:{source:'binance',symbol:'BTCUSDT',interval:'5m'},candles,book:{bids:[{price:'129',quantity:'5'}],asks:[{price:'131',quantity:'5'}]},trades:[{time:1700000000000,price:'130',quantity:'0.5',sell:false}],status:'ready',detail:'Mock public spot',local_us:23,last_update_ms:1700000000000},fresh:true,book_age_ms:12,account:{equity:'10000',cash:'10000',realized:'0',fees:'0',positions:{},fills:[]},fee_bps:10,max_order_notional:2500};
}
function setup({seed=true}={}){
 const elements=Object.fromEntries([...ids].map(i=>[i,new Element()]));
 const queues=[];const calls=[];
 const document={getElementById:id=>{assert.ok(elements[id],'missing HTML id '+id);return elements[id];},querySelectorAll:()=>[]};
 const context=vm.createContext({document,window:{devicePixelRatio:1},ResizeObserver:class{observe(){}},requestAnimationFrame:fn=>fn(),setTimeout:()=>{},fetch:(url,options)=>{calls.push({url,options}); if(!queues.length)return new Promise(()=>{}); const r=queues.shift();return Promise.resolve({ok:r.ok??true,text:async()=>JSON.stringify(r.body)});},console});
 vm.runInContext(script,context);
 function run(js){return vm.runInContext(js,context);}
 context.data=fixture();if(seed)run('state=data;selected=data.market.selection;online=true;render();');
 return{elements,context,run,queues,calls};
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
