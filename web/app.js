'use strict';
const $ = id => document.getElementById(id);
const SYMBOLS = ['BTCUSDT','ETHUSDT','SOLUSDT','BNBUSDT','XRPUSDT'];
const INTERVALS = ['1m','5m','15m','1h','4h','1d'];
const NAMES={BTC:'Bitcoin',ETH:'Ethereum',SOL:'Solana',BNB:'BNB',XRP:'XRP'};
let state=null, selected={source:'binance',symbol:'BTCUSDT',interval:'5m'}, targetGeneration=0;
let busySelection=false, busyOrder=false, busyResearch=false, online=false, side='buy', page='market', report=null, lastGeneration=0, pollVersion=0;
let chartMode='candles', showSma=true, showEma=false, showVolume=true, visibleCount=110, offset=0, pointer=null, drag=null;
const fmt=(n,d=2)=>Number.isFinite(Number(n))?Number(n).toLocaleString('en-US',{minimumFractionDigits:d,maximumFractionDigits:d}):'—';
const raw=(n,d=6)=>Number.isFinite(Number(n))?Number(n).toLocaleString('en-US',{maximumFractionDigits:d}):'—';
const priceFmt=n=>fmt(n,Math.abs(Number(n))<10?4:2);
const asset=s=>s.replace(/USDT$/,'');
const time=t=>new Date(t).toISOString().slice(11,19);
const esc=s=>String(s).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
function set(id,value){$(id).textContent=value;}
function signed(id,value,suffix=''){const e=$(id), n=Number(value);e.textContent=(n>0?'+':'')+fmt(n)+suffix;e.classList.toggle('positive',n>0);e.classList.toggle('negative',n<0);}
function status(id,message,kind=''){const e=$(id);e.textContent=message;e.className='form-status'+(kind?' '+kind:'');}
function notice(message=''){set('notice',message);$('notice').hidden=!message;}
async function api(path,body){
  const options=body?{method:'POST',headers:{'Content-Type':'application/json','X-Terminal-Request':'1'},body:JSON.stringify(body)}:{cache:'no-store'};
  const response=await fetch(path,options);
  const text=await response.text();let data;
  try{data=JSON.parse(text);}catch{throw new Error('Local engine returned an invalid response');}
  if(!response.ok)throw new Error(data.error||'Local engine request failed');
  return data;
}
function actionAvailability(){
  const fresh=online&&state?.fresh&&!busySelection;
  $('submitOrder').disabled=!fresh||busyOrder;
  $('runTest').disabled=!online||busySelection||busyResearch||!(state?.market.candles.filter(c=>c.closed).length>3);
  $('source').disabled=busySelection;
}
async function poll(){
  const version=pollVersion;
  try{
    const data=await api('/api/state');
    if(version===pollVersion&&!busySelection&&data.market.generation>=targetGeneration){
      online=true;notice();state=data;selected=data.market.selection;
      if(lastGeneration!==data.market.generation){
        lastGeneration=data.market.generation;offset=0;pointer=null;report=null;drawResearch();
        status('orderStatus',data.fresh?'Paper orders use current visible depth.':'Awaiting fresh market data');status('researchStatus','Configure and run a research replay.');
      }
      render();
    }
  }catch(e){
    online=false;notice('Local engine unavailable. Start the Rust server and reload. '+e.message);
    $('status').className='health-status offline';set('status','Offline');set('timing','Last snapshot is not live');
    actionAvailability();
  }finally{setTimeout(poll,400);}
}
async function changeSelection(change){
  if(busySelection)return;
  busySelection=true;pollVersion++;actionAvailability();notice();
  const next={...selected,...change};
  try{
    const res=await api('/api/select',next);
    targetGeneration=res.generation;selected=next;state=null;report=null;pointer=null;offset=0;renderControls();draw();drawResearch();
    $('chartEmpty').hidden=false;set('chartEmpty','Waiting for candle history');set('status','Connecting');
    set('price','—');set('rangeHigh','—');set('rangeLow','—');set('spread','—');set('midPrice','—');set('bookSpread','Spread —');
    set('chartReadout','Waiting for selected market');$('asks').innerHTML='';$('bids').innerHTML='';$('marketTrades').innerHTML='';
    set('equity','—');set('cash','—');set('realized','—');set('fees','—');$('positions').innerHTML='';$('fills').innerHTML='';
    set('positionCount','0');set('fillCount','0');status('orderStatus','Awaiting fresh market data');status('researchStatus','Awaiting closed candles');
  }catch(e){notice(e.message);$('source').value=selected.source;}
  finally{busySelection=false;actionAvailability();}
}
function renderControls(){
  const key=selected.symbol+selected.interval+selected.source;
  if($('watchlist').dataset.key!==key){
    $('watchlist').dataset.key=key;
    $('watchlist').innerHTML=SYMBOLS.map(s=>'<button class="watch-row '+(s===selected.symbol?'active':'')+'" data-symbol="'+s+'"><span class="coin-icon">'+asset(s)+'</span><span class="coin-info"><b>'+asset(s)+'/USDT</b><small>'+NAMES[asset(s)]+'</small></span>'+(s===selected.symbol?'<span class="arrow">›</span>':'')+'</button>').join('');
    $('intervals').innerHTML=INTERVALS.map(i=>'<button class="'+(i===selected.interval?'active':'')+'" data-interval="'+i+'">'+i+'</button>').join('');
  }
  $('source').value=selected.source;set('symbolTitle',asset(selected.symbol));set('assetIcon',asset(selected.symbol));
  set('orderAsset',asset(selected.symbol));set('chartLabel',asset(selected.symbol)+' / USDT · '+selected.interval);
  set('sourceDescription',selected.source==='demo'?'Synthetic market · no exchange orders':'Binance public spot · simulated orders only');
  set('accountMode',selected.source==='demo'?'DEMO ACCOUNT':'BINANCE PAPER');
  set('researchMarket',selected.symbol+' · '+selected.interval);
}
function renderBook(m){
  const bids=m.book.bids.slice(0,8),asks=m.book.asks.slice(0,8).reverse();
  const max=Math.max(1,...bids.concat(asks).map(l=>Number(l.quantity)));
  const line=(l,kind)=>'<div class="order-row book-line"><div class="depth-bar '+kind+'" style="width:'+Math.min(100,Number(l.quantity)/max*100)+'%"></div><span class="'+(kind==='ask'?'negative':'positive')+'">'+priceFmt(l.price)+'</span><span>'+raw(l.quantity)+'</span></div>';
  $('asks').innerHTML=asks.map(l=>line(l,'ask')).join('');
  $('bids').innerHTML=bids.map(l=>line(l,'bid')).join('');
  const ask=Number(m.book.asks[0]?.price),bid=Number(m.book.bids[0]?.price);
  if(Number.isFinite(ask)&&Number.isFinite(bid)){
    const mid=(ask+bid)/2;
    set('midPrice',priceFmt(mid));set('bookSpread','Spread '+priceFmt(ask-bid));set('spread',fmt((ask-bid)/mid*100,3)+'%');
  }else{set('midPrice','—');set('bookSpread','Spread —');set('spread','—');}
  $('marketTrades').innerHTML=m.trades.slice(0,12).map(t=>'<div class="trade-row"><span class="'+(t.sell?'negative':'positive')+'">'+priceFmt(t.price)+'</span><span>'+raw(t.quantity)+'</span><span>'+time(t.time)+'</span></div>').join('');
}
function table(headers,rows){return rows.length?'<table><thead><tr>'+headers.map(h=>'<th>'+h+'</th>').join('')+'</tr></thead><tbody>'+rows.map(r=>'<tr>'+r.map(c=>'<td>'+c+'</td>').join('')+'</tr>').join('')+'</tbody></table>':'<div class="empty">Nothing to display yet.</div>';}
function renderPortfolio(a){
  set('equity',fmt(a.equity));set('cash',fmt(a.cash));signed('realized',a.realized);set('fees',fmt(a.fees));
  const positions=Object.entries(a.positions);set('positionCount',positions.length);set('fillCount',a.fills.length);
  $('positions').innerHTML=table(['Asset','Quantity','Avg cost','Last mark','Unrealized'],positions.map(([s,p])=>{
    const q=Number(p.quantity),c=Number(p.cost),mark=Number(p.mark),pnl=q*mark-c;const stale=Date.now()-p.mark_time>10000;
    return [esc(s),raw(q,8),priceFmt(c/q),priceFmt(mark)+(stale?' · last':''),
      '<span class="'+(pnl>=0?'positive':'negative')+'">'+(pnl>0?'+':'')+fmt(pnl)+'</span>'];
  }));
  $('fills').innerHTML=table(['UTC','Market','Side','Quantity','Avg fill','Fee','Realized'],a.fills.map(f=>[time(f.time),esc(f.symbol),'<span class="'+(f.side==='buy'?'positive':'negative')+'">'+esc(f.side.toUpperCase())+'</span>',raw(f.quantity,8),priceFmt(f.price),fmt(f.fee,4),fmt(f.realized)]));
}
function render(){
  if(!state)return;
  const m=state.market;renderControls();
  const candles=m.candles, last=candles.at(-1);
  set('price',last?priceFmt(last.close):'—');
  if(last){const change=(last.close-last.open)/last.open*100; signed('priceMove',change,state.fresh&&online?'% · current candle':'% · last observed candle');}else set('priceMove','Awaiting data');
  const lo=candles.length?Math.min(...candles.map(c=>c.low)):NaN,hi=candles.length?Math.max(...candles.map(c=>c.high)):NaN;
  set('rangeHigh',priceFmt(hi));set('rangeLow',priceFmt(lo));
  const ready=state.fresh&&online, feedName=m.selection.source==='demo'?'Demo':'Binance';
  $('status').className='health-status '+(ready?'ready':'offline');
  $('status').textContent=ready?'● '+feedName+' connected':(m.status==='ready'?'● Stale '+feedName+' data':'● '+feedName+' '+m.status);
  if(!busyOrder){
    const waiting='Awaiting fresh market data';
    if(!ready)status('orderStatus',waiting);
    else if($('orderStatus').textContent===waiting)status('orderStatus','Paper orders use current visible depth.');
  }
  set('timing',m.last_update_ms?('Last frame '+time(m.last_update_ms)+' UTC'):'Market update —');
  set('connectionDetail',m.detail);set('bookAge',state.book_age_ms==null?'—':state.book_age_ms+' ms');
  set('frameTime',m.last_update_ms?m.local_us+' µs':'—');set('feeRate',fmt(state.fee_bps/100,2)+'%');set('orderLimit',fmt(state.max_order_notional,0)+' USDT');
  renderBook(m);renderPortfolio(state.account);estimate();draw();actionAvailability();
}
function estimate(){
  const q=Number($('quantity').value),levels=side==='buy'?state?.market.book.asks:state?.market.book.bids;
  if(!online||!state?.fresh||!levels||!q||q<=0){set('estimated','—');return;}
  let remaining=q,total=0;
  for(const l of levels){const take=Math.min(remaining,Number(l.quantity));total+=take*Number(l.price);remaining-=take;if(remaining<=1e-10)break;}
  set('estimated',remaining>1e-10?'Insufficient depth':fmt(total)+' USDT');
}
$('watchlist').addEventListener('click',e=>{const b=e.target.closest('[data-symbol]');if(b)changeSelection({symbol:b.dataset.symbol});});
$('intervals').addEventListener('click',e=>{const b=e.target.closest('[data-interval]');if(b)changeSelection({interval:b.dataset.interval});});
$('source').addEventListener('change',e=>changeSelection({source:e.target.value}));
document.querySelectorAll('.nav').forEach(b=>b.addEventListener('click',()=>{
  page=b.dataset.page;document.querySelectorAll('.nav').forEach(x=>x.classList.toggle('active',x===b));
  $('marketPage').hidden=page!=='market';$('researchPage').hidden=page!=='research';requestAnimationFrame(()=>{draw();drawResearch();});
}));
document.querySelectorAll('[data-tab]').forEach(b=>b.addEventListener('click',()=>{
  document.querySelectorAll('[data-tab]').forEach(x=>x.classList.toggle('active',x===b));$('positions').hidden=b.dataset.tab!=='positions';$('fills').hidden=b.dataset.tab!=='fills';
}));
function pickSide(next){side=next;const buy=side==='buy';$('buySide').classList.toggle('active',buy);$('sellSide').classList.toggle('active',!buy);$('buySide').setAttribute('aria-pressed',String(buy));$('sellSide').setAttribute('aria-pressed',String(!buy));$('submitOrder').className='primary '+side;set('submitOrder','Simulate '+side);estimate();}
$('buySide').addEventListener('click',()=>pickSide('buy'));$('sellSide').addEventListener('click',()=>pickSide('sell'));$('quantity').addEventListener('input',estimate);
$('orderForm').addEventListener('submit',async e=>{
  e.preventDefault();if(busyOrder||!state?.fresh||!online||busySelection)return;
  busyOrder=true;actionAvailability();status('orderStatus','Simulating against the current depth snapshot…');
  const generation=state.market.generation;
  try{const fill=await api('/api/paper/orders',{side,quantity:$('quantity').value,generation});if(state?.market.generation===generation)status('orderStatus','Filled '+raw(fill.quantity,8)+' '+asset(fill.symbol)+' at '+priceFmt(fill.price)+' USDT (simulated).','success');}
  catch(e){status('orderStatus',e.message,'error');}finally{busyOrder=false;actionAvailability();}
});
$('researchForm').addEventListener('submit',async e=>{
  e.preventDefault();if(busyResearch||!state||!online||busySelection)return;
  busyResearch=true;actionAvailability();status('researchStatus','Running…');
  const request={generation:state.market.generation,fast:Number($('fast').value),slow:Number($('slow').value),capital:Number($('capital').value),fee_bps:Number($('feeBps').value),slippage_bps:Number($('slippageBps').value)};
  try{const result=await api('/api/backtest',request);if(state?.market.generation===request.generation){report=result;status('researchStatus','Evaluated '+result.bars+' closed bars.','success');drawResearch();}}
  catch(e){status('researchStatus',e.message,'error');}finally{busyResearch=false;actionAvailability();}
});
// Canvas chart: a bounded visible window, device-pixel-ratio scaling, and UI-only indicators.
const canvas=$('chart'), equityCanvas=$('equityChart');
function canvasContext(c){
  const r=c.getBoundingClientRect();if(r.width<2||r.height<2)return null;
  const dpr=Math.min(window.devicePixelRatio||1,2), w=r.width,h=r.height;
  if(c.width!==Math.round(w*dpr)||c.height!==Math.round(h*dpr)){c.width=Math.round(w*dpr);c.height=Math.round(h*dpr);}
  const ctx=c.getContext('2d');ctx.setTransform(dpr,0,0,dpr,0,0);ctx.clearRect(0,0,w,h);return {ctx,w,h};
}
function sma(c,p){let sum=0;return c.map((x,i)=>{sum+=x.close;if(i>=p)sum-=c[i-p].close;return i+1>=p?sum/p:null;});}
function ema(c,p){let value=null;const k=2/(p+1);return c.map((x,i)=>{value=value==null?x.close:x.close*k+value*(1-k);return i+1>=p?value:null;});}
function line(ctx,data,positions,color,width=1.5){ctx.beginPath();ctx.strokeStyle=color;ctx.lineWidth=width;let started=false;data.forEach((v,i)=>{if(v==null||!Number.isFinite(v)){started=false;return;}const [x,y]=positions(v,i);if(started)ctx.lineTo(x,y);else{ctx.moveTo(x,y);started=true;}});ctx.stroke();}
function gridLine(ctx,x1,y1,x2,y2,color='#253344'){ctx.beginPath();ctx.strokeStyle=color;ctx.lineWidth=1;ctx.moveTo(x1,y1);ctx.lineTo(x2,y2);ctx.stroke();}
function draw(){
  if(page!=='market')return;
  const surface=canvasContext(canvas);if(!surface)return;const{ctx,w,h}=surface,all=state?.market.candles||[];
  $('chartEmpty').hidden=all.length>0;if(!all.length)return;
  visibleCount=Math.max(12,Math.min(300,visibleCount));offset=Math.max(0,Math.min(Math.max(0,all.length-12),offset));
  const end=Math.max(1,all.length-offset),start=Math.max(0,end-visibleCount),candles=all.slice(start,end);
  if(!candles.length)return;
  const left=14,right=w-76,top=13,bottom=h-28,volH=showVolume?Math.min(75,(bottom-top)*.23):0,priceBottom=bottom-volH-(showVolume?8:0);
  if(right-left<40||priceBottom<=top)return;
  const smaValues=showSma?sma(all,20).slice(start,end):[],emaValues=showEma?ema(all,50).slice(start,end):[];
  const lows=candles.map(c=>c.low).concat(smaValues.filter(v=>v!=null),emaValues.filter(v=>v!=null));
  const highs=candles.map(c=>c.high).concat(smaValues.filter(v=>v!=null),emaValues.filter(v=>v!=null));
  let min=Math.min(...lows),max=Math.max(...highs);const pad=Math.max((max-min)*.08,max*.00005,1e-8);min-=pad;max+=pad;
  const y=v=>top+(max-v)/(max-min)*(priceBottom-top);
  const step=(right-left)/candles.length,x=i=>left+(i+.5)*step;
  ctx.font='10px system-ui';ctx.textBaseline='middle';
  for(let i=0;i<=5;i++){const v=max-(max-min)*i/5,yy=y(v);gridLine(ctx,left,yy,right,yy);ctx.fillStyle='#8394aa';ctx.fillText(priceFmt(v),right+7,yy);}
  const marks=Math.max(2,Math.floor((right-left)/95));
  for(let i=0;i<marks;i++){const idx=Math.min(candles.length-1,Math.round(i*(candles.length-1)/(marks-1)));const xx=x(idx);gridLine(ctx,xx,top,xx,bottom,'#1b293b');const date=new Date(candles[idx].time);ctx.fillStyle='#8394aa';ctx.textAlign='center';ctx.fillText(selected.interval==='1d'?date.toISOString().slice(5,10):date.toISOString().slice(11,16),Math.min(right-15,Math.max(left+15,xx)),bottom+15);ctx.textAlign='left';}
  const volumes=candles.map(c=>c.volume);const volMax=Math.max(1,...volumes);
  if(showVolume){gridLine(ctx,left,priceBottom+4,right,priceBottom+4);candles.forEach((c,i)=>{ctx.fillStyle=c.close>=c.open?'#226a63':'#653947';const bh=c.volume/volMax*volH;ctx.fillRect(x(i)-Math.max(1,step*.65)/2,bottom-bh,Math.max(1,step*.65),bh);});}
  if(chartMode==='candles'){candles.forEach((c,i)=>{const color=c.close>=c.open?'#42d6aa':'#f27c92',xx=x(i),bw=Math.max(1,Math.min(14,step*.65));gridLine(ctx,xx,y(c.high),xx,y(c.low),color);ctx.fillStyle=color;ctx.fillRect(xx-bw/2,Math.min(y(c.open),y(c.close)),bw,Math.max(1,Math.abs(y(c.open)-y(c.close))));});}
  else line(ctx,candles.map(c=>c.close),(v,i)=>[x(i),y(v)],'#77b9ff',2);
  if(showSma)line(ctx,smaValues,(v,i)=>[x(i),y(v)],'#74b7ff');
  if(showEma)line(ctx,emaValues,(v,i)=>[x(i),y(v)],'#f0b86a');
  const last=candles.at(-1);ctx.setLineDash([4,4]);gridLine(ctx,left,y(last.close),right,y(last.close),'#6684a7');ctx.setLineDash([]);
  ctx.fillStyle='#31516e';ctx.fillRect(right+1,y(last.close)-9,w-right-1,18);ctx.fillStyle='#f0f6fc';ctx.fillText(priceFmt(last.close),right+5,y(last.close));
  let chosen=last;
  if(pointer&&pointer.x>=left&&pointer.x<=right&&pointer.y>=top&&pointer.y<=bottom){const i=Math.max(0,Math.min(candles.length-1,Math.floor((pointer.x-left)/step)));chosen=candles[i];ctx.setLineDash([3,3]);gridLine(ctx,x(i),top,x(i),bottom,'#7891ad');gridLine(ctx,left,pointer.y,right,pointer.y,'#7891ad');ctx.setLineDash([]);const t=new Date(chosen.time).toISOString().slice(5,16).replace('T',' ');const tx=Math.min(right-80,Math.max(left,x(i)-40));ctx.fillStyle='#29415b';ctx.fillRect(tx,bottom+5,80,19);ctx.fillStyle='#e6edf5';ctx.fillText(t,tx+5,bottom+14);}
  set('chartReadout','O '+priceFmt(chosen.open)+'   H '+priceFmt(chosen.high)+'   L '+priceFmt(chosen.low)+'   C '+priceFmt(chosen.close)+'   Vol '+raw(chosen.volume,2));
}
function drawResearch(){
  if(!report){$('researchMetrics').innerHTML='<div class="empty">Run a backtest to view results.</div>';canvasContext(equityCanvas);return;}
  const r=report;
  const metric=(name,val,type='')=>'<div><span>'+name+'</span><strong class="'+type+'">'+val+'</strong></div>';
  $('researchMetrics').innerHTML=metric('Ending equity',fmt(r.final_equity)+' USDT')+metric('Net return',fmt(r.net_return_pct)+'%',r.net_return_pct>=0?'positive':'negative')+metric('Buy & hold',fmt(r.benchmark_pct)+'%')+metric('Max drawdown',fmt(r.max_drawdown_pct)+'%','negative')+metric('Completed trades',r.completed_trades)+metric('Win rate',fmt(r.win_rate_pct)+'%')+metric('Total executions',r.trades)+metric('Simulated fees',fmt(r.fees)+' USDT');
  const s=canvasContext(equityCanvas);if(!s||!r.curve.length)return;
  const{ctx,w,h}=s, data=r.curve,left=15,right=w-80,top=16,bottom=h-28, vals=data.flatMap(p=>[p.equity,p.benchmark]);
  let lo=Math.min(...vals),hi=Math.max(...vals);const pad=Math.max((hi-lo)*.12,1);lo-=pad;hi+=pad;
  const x=i=>left+i/Math.max(1,data.length-1)*(right-left),y=v=>top+(hi-v)/(hi-lo)*(bottom-top);
  ctx.font='10px system-ui';ctx.textBaseline='middle';for(let i=0;i<=5;i++){const v=hi-(hi-lo)*i/5;gridLine(ctx,left,y(v),right,y(v));ctx.fillStyle='#8394aa';ctx.fillText(fmt(v,0),right+6,y(v));}
  line(ctx,data.map(p=>p.benchmark),(v,i)=>[x(i),y(v)],'#f0b86a',1.7);line(ctx,data.map(p=>p.equity),(v,i)=>[x(i),y(v)],'#74b7ff',2);
  ctx.fillStyle='#8394aa';for(let i=0;i<4;i++){const j=Math.round((data.length-1)*i/3);ctx.fillText(new Date(data[j].time).toISOString().slice(5,10),Math.min(right-33,x(j)),bottom+15);}
}
canvas.addEventListener('wheel',e=>{e.preventDefault();visibleCount=Math.round(visibleCount*(e.deltaY>0?1.14:.87));draw();},{passive:false});
canvas.addEventListener('pointerdown',e=>{canvas.setPointerCapture(e.pointerId);drag={start:e.offsetX,offset};pointer={x:e.offsetX,y:e.offsetY};draw();});
canvas.addEventListener('pointermove',e=>{pointer={x:e.offsetX,y:e.offsetY};if(drag)offset=drag.offset+Math.round((e.offsetX-drag.start)/Math.max(2,(canvas.clientWidth-90)/visibleCount));draw();});
canvas.addEventListener('pointerup',()=>{drag=null;draw();});canvas.addEventListener('pointercancel',()=>{drag=null;pointer=null;draw();});canvas.addEventListener('pointerleave',()=>{if(!drag){pointer=null;draw();}});
$('resetView').addEventListener('click',()=>{offset=0;visibleCount=110;pointer=null;draw();});
$('chartType').addEventListener('click',()=>{chartMode=chartMode==='candles'?'line':'candles';set('chartType',chartMode==='candles'?'Candles':'Line');draw();});
for(const [id,fn] of [['smaToggle',()=>showSma=!showSma],['emaToggle',()=>showEma=!showEma],['volumeToggle',()=>showVolume=!showVolume]])$(id).addEventListener('click',()=>{const v=fn();$(id).classList.toggle('active',v);$(id).setAttribute('aria-pressed',String(v));draw();});
new ResizeObserver(()=>draw()).observe($('chartArea'));new ResizeObserver(()=>{if(page==='research')drawResearch();}).observe(equityCanvas.parentElement);
renderControls();actionAvailability();poll();
