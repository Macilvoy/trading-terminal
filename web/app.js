'use strict';
const $ = id => document.getElementById(id);
const SYMBOLS = ['BTCUSDT','ETHUSDT','SOLUSDT','BNBUSDT','XRPUSDT'];
const INTERVALS = ['1m','5m','15m','1h','4h','1d'];
const NAMES={BTC:'Bitcoin',ETH:'Ethereum',SOL:'Solana',BNB:'BNB',XRP:'XRP'};
let state=null, selected={source:'binance',symbol:'BTCUSDT',interval:'5m'}, targetGeneration=0;
let busySelection=false, busyOrder=false, busyResearch=false, online=false, side='buy', page='market', report=null, lastGeneration=0, pollVersion=0;
let chartMode='candles', showSma=true, showEma=false, showVolume=true, visibleCount=110, offset=0, pointer=null, drag=null;
let orderType='market',busyMax=false,busyAuto=false,showBoll=false,showVwap=false,oscMode='',axis=null,drawingMode='pan',drawingAnchor=null,drawingMessage='';
let replay=null,screenData=null,screenBusy=false,screenRequested=0,optimized=null;
let archiveMode=false,archivePage=null,archiveBusy=false,archiveVersion=0,historyControlBusy=false,historyControlError="",archiveError="";
let sizeVersion=0, maxInput=null, fullChart=false, tradesView=false, cachedFills=null;
const WORKSPACE_KEY='trading-terminal.workspace.v1',MAX_WATCH=24,MAX_LAYOUTS=6,MAX_DRAWING_KEYS=32,MAX_DRAWINGS=24;
const DEFAULT_PERIODS={smaPeriod:20,emaPeriod:50,bollPeriod:20,bollDeviation:2,rsiPeriod:14,atrPeriod:14,macdFast:12,macdSlow:26,macdSignal:9};
const DEFAULT_VIEW={mode:'candles',sma:true,ema:false,volume:true,boll:false,vwap:false,osc:'',zoom:110,expanded:false,periods:DEFAULT_PERIODS};
let periods={...DEFAULT_PERIODS},workspaceWarning='',watchMessage='',zoomSavePending=false;
let workspace=loadWorkspace();
let performanceData=null,performanceRange='24h',performanceRequested=0,performanceVersion=0,performanceBusy=false,performanceExportBusy=false,performancePointer=null;
// Reuse locale formatters across book rows and pointer redraws.
const formatters=new Map();
function numeric(value,min,max){
  const n=Number(value);
  if(!Number.isFinite(n))return '—';
  const key=min*10+max;
  if(!formatters.has(key))formatters.set(key,new Intl.NumberFormat('en-US',{minimumFractionDigits:min,maximumFractionDigits:max}));
  return formatters.get(key).format(n);
}
const fmt=(n,d=2)=>numeric(n,d,d);
const raw=(n,d=6)=>numeric(n,0,d);
const priceFmt=n=>{
  const v=Math.abs(Number(n));
  return fmt(n,v>0&&v<1?Math.min(8,Math.max(4,4-Math.floor(Math.log10(v)))):v<10?4:2);
};
const asset=s=>s.replace(/USDT$/,'');
const time=t=>new Date(t).toISOString().slice(11,19);
const esc=s=>String(s).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
function set(id,value){const el=$(id);if(el.textContent!==String(value))el.textContent=value;}
function signed(id,value,suffix=''){const e=$(id), n=Number(value);e.textContent=(n>0?'+':'')+fmt(n)+suffix;e.classList.toggle('positive',n>0);e.classList.toggle('negative',n<0);}
function status(id,message,kind=''){const e=$(id);e.textContent=message;e.className='form-status'+(kind?' '+kind:'');}
function notice(message=''){set('notice',message);$('notice').hidden=!message;}
// Versioned, bounded UI-only preferences. Never persist credentials, balances,
// selections or automation state here; each desktop/browser profile is independent.
function validWatchSymbol(symbol,source){
  return typeof symbol==='string'&&(source==='demo'?SYMBOLS.includes(symbol):/^[A-Z0-9]{1,20}USDT$/.test(symbol));
}
function scopedDrawingKey(sel=selected){return sel.source+':'+sel.symbol+':'+sel.interval;}
function validDrawingKey(key){
  const parts=key.split(':');
  return parts.length===3&&['binance','demo'].includes(parts[0])&&validWatchSymbol(parts[1],parts[0])&&INTERVALS.includes(parts[2]);
}
function validPrice(n){return typeof n==='number'&&Number.isFinite(n)&&n>0&&n<=1e15;}
function validAnchor(a){return !!a&&Number.isSafeInteger(a.time)&&a.time>=0&&a.time<=8_640_000_000_000_000&&validPrice(a.price);}
function normalizeDrawing(d){
  if(d?.kind==='level'&&validPrice(d.price))return {kind:'level',price:d.price};
  if(['trend','fib'].includes(d?.kind)&&validAnchor(d.a)&&validAnchor(d.b)&&d.a.time!==d.b.time)
    return {kind:d.kind,a:{time:d.a.time,price:d.a.price},b:{time:d.b.time,price:d.b.price}};
  return null;
}
function validPeriod(key,n){
  return typeof n==='number'&&Number.isFinite(n)&&(key==='bollDeviation'?n>=0.5&&n<=5&&Math.abs(n*10-Math.round(n*10))<1e-8:Number.isInteger(n)&&n>=2&&n<=200);
}
function normalizeView(v){
  const view={...DEFAULT_VIEW,periods:{...DEFAULT_PERIODS}};
  if(!v||typeof v!=='object')return view;
  for(const key of ['sma','ema','volume','boll','vwap','expanded'])if(typeof v[key]==='boolean')view[key]=v[key];
  if(['candles','line'].includes(v.mode))view.mode=v.mode;
  if(['','rsi','macd','atr'].includes(v.osc))view.osc=v.osc;
  if(Number.isInteger(v.zoom)&&v.zoom>=12&&v.zoom<=1000)view.zoom=v.zoom;
  for(const key of Object.keys(DEFAULT_PERIODS))if(validPeriod(key,v.periods?.[key]))view.periods[key]=v.periods[key];
  if(view.periods.macdFast>=view.periods.macdSlow){view.periods.macdFast=12;view.periods.macdSlow=26;}
  return view;
}
function cleanLayoutName(name){return typeof name==='string'?name.trim().replace(/\s+/g,' ').slice(0,28):'';}
function normalizeWorkspace(value){
  const v=value&&value.version===1?value:{};
  const result={version:1,current:normalizeView(v.current),watch:{},layouts:[],drawings:{}};
  for(const source of ['binance','demo']){
    const list=v.watch?.[source];
    result.watch[source]=Array.isArray(list)?[...new Set(list.filter(s=>validWatchSymbol(s,source)))].slice(0,MAX_WATCH):SYMBOLS.slice();
  }
  if(Array.isArray(v.layouts))for(const item of v.layouts.slice(0,MAX_LAYOUTS)){
    const name=cleanLayoutName(item?.name);
    if(name&&!result.layouts.some(p=>p.name.toLowerCase()===name.toLowerCase()))result.layouts.push({name,view:normalizeView(item.view)});
  }
  if(v.drawings&&typeof v.drawings==='object'&&!Array.isArray(v.drawings)){
    for(const key of Object.keys(v.drawings).filter(validDrawingKey).slice(0,MAX_DRAWING_KEYS)){
      const rows=v.drawings[key];if(!Array.isArray(rows))continue;
      const clean=rows.slice(0,MAX_DRAWINGS).map(normalizeDrawing).filter(Boolean);
      if(clean.length)result.drawings[key]=clean;
    }
  }
  return result;
}
function loadWorkspace(){
  try{
    const data=window.localStorage.getItem(WORKSPACE_KEY);
    if(data===null)return normalizeWorkspace(null);
    if(typeof data!=='string'||data.length>128*1024)throw new Error('Invalid preference size');
    const value=JSON.parse(data);
    if(value?.version!==1)throw new Error('Unknown preference version');
    return normalizeWorkspace(value);
  }catch{
    workspaceWarning='Workspace preferences unavailable or invalid. Defaults loaded; changes may be session-only.';
    return normalizeWorkspace(null);
  }
}
function renderWorkspaceWarning(){
  set('workspaceWarning',workspaceWarning);$('workspaceWarning').hidden=!workspaceWarning;
}
function saveWorkspace(){
  try{window.localStorage.setItem(WORKSPACE_KEY,JSON.stringify(workspace));workspaceWarning='';renderWorkspaceWarning();return true;}
  catch{workspaceWarning='Could not save workspace preferences; changes remain in this session.';renderWorkspaceWarning();return false;}
}
function currentView(){
  return normalizeView({mode:chartMode,sma:showSma,ema:showEma,volume:showVolume,boll:showBoll,vwap:showVwap,osc:oscMode,zoom:visibleCount,expanded:fullChart,periods});
}
function persistView(){workspace.current=currentView();return saveWorkspace();}
function setExpanded(value){
  fullChart=value;$('marketPage').classList.toggle('expanded',fullChart);
  $('expandChart').setAttribute('aria-pressed',String(fullChart));
  $('expandChart').setAttribute('aria-label',fullChart?'Restore layout':'Expand chart');
  $('expandChart').title=fullChart?'Restore layout':'Expand chart';
}
function refreshStudyControls(){
  set('chartType',chartMode==='candles'?'Candles':'Line');
  for(const [id,enabled,label] of [
    ['smaToggle',showSma,'SMA '+periods.smaPeriod],['emaToggle',showEma,'EMA '+periods.emaPeriod],
    ['bollToggle',showBoll,'Bollinger '+periods.bollPeriod+'/'+raw(periods.bollDeviation,1)],
    ['vwapToggle',showVwap,'VWAP'],['volumeToggle',showVolume,'Volume'],
    ['rsiToggle',oscMode==='rsi','RSI '+periods.rsiPeriod],['macdToggle',oscMode==='macd','MACD '+periods.macdFast+'/'+periods.macdSlow+'/'+periods.macdSignal],
    ['atrToggle',oscMode==='atr','ATR '+periods.atrPeriod]
  ]){set(id,label);$(id).classList.toggle('active',enabled);$(id).setAttribute('aria-pressed',String(enabled));}
  $('smaToggle').title='Simple moving average, '+periods.smaPeriod+' bars';
  $('emaToggle').title='Exponential moving average, '+periods.emaPeriod+' bars';
}
function applyView(value){
  const v=normalizeView(value);
  chartMode=v.mode;showSma=v.sma;showEma=v.ema;showVolume=v.volume;showBoll=v.boll;showVwap=v.vwap;oscMode=v.osc;
  visibleCount=v.zoom;offset=0;pointer=null;periods={...v.periods};setExpanded(v.expanded);refreshStudyControls();
}
function fillIndicatorForm(){for(const key of Object.keys(DEFAULT_PERIODS))$(key).value=String(periods[key]);set('indicatorStatus','');}
function periodDraft(){
  const out={};
  for(const key of Object.keys(DEFAULT_PERIODS)){
    const n=$(key).value===''?NaN:Number($(key).value);
    if(!validPeriod(key,n))throw new Error('Periods must be whole numbers from 2 to 200; deviation 0.5–5.0.');
    out[key]=n;
  }
  if(out.macdFast>=out.macdSlow)throw new Error('MACD fast period must be less than slow period.');
  return out;
}
function renderLayoutOptions(index=0){
  $('layoutSelect').innerHTML=workspace.layouts.length?workspace.layouts.map((l,i)=>'<option value="'+i+'">'+esc(l.name)+'</option>').join(''):'<option value="">No saved layouts</option>';
  $('layoutSelect').value=workspace.layouts.length?String(Math.min(index,workspace.layouts.length-1)):'';
  $('loadLayout').disabled=!workspace.layouts.length;$('deleteLayout').disabled=!workspace.layouts.length;
}
function saveNamedLayout(){
  const name=cleanLayoutName($('layoutName').value);
  if(!name){set('layoutStatus','Enter a layout name.');return;}
  let i=workspace.layouts.findIndex(l=>l.name.toLowerCase()===name.toLowerCase());
  if(i<0&&workspace.layouts.length>=MAX_LAYOUTS){set('layoutStatus','Six layouts saved. Delete one or reuse its name.');return;}
  try{periods=periodDraft();}catch(e){set('indicatorStatus',e.message);return;}
  refreshStudyControls();const v=currentView();workspace.current=v;
  if(i<0){i=workspace.layouts.length;workspace.layouts.push({name,view:v});}
  else workspace.layouts[i]={name,view:v};
  const ok=saveWorkspace();renderLayoutOptions(i);set('layoutStatus',ok?'Saved '+name+'.':'Layout saved in this session only.');
  draw();
}
function selectedLayoutIndex(){const value=$('layoutSelect').value;return value!==''&&Number.isInteger(Number(value))?Number(value):-1;}
$('openChartSettings').addEventListener('click',()=>{
  $('studyMenu').open=false;fillIndicatorForm();renderLayoutOptions();$('layoutName').value='';
  set('layoutStatus','Up to six layouts. Includes chart type, indicators, zoom and expanded view.');
  $('chartSettings').showModal();
});
$('closeChartSettings').addEventListener('click',()=>$('chartSettings').close());
$('indicatorForm').addEventListener('submit',e=>{
  e.preventDefault();try{periods=periodDraft();refreshStudyControls();const ok=persistView();set('indicatorStatus',ok?'Settings saved.':'Applied in this session only.');draw();}
  catch(e){set('indicatorStatus',e.message);}
});
$('resetStudies').addEventListener('click',()=>{applyView(DEFAULT_VIEW);fillIndicatorForm();const ok=persistView();draw();set('indicatorStatus',ok?'Default chart settings restored.':'Defaults restored in this session only.');});
$('saveLayout').addEventListener('click',saveNamedLayout);
$('loadLayout').addEventListener('click',()=>{
  const layout=workspace.layouts[selectedLayoutIndex()];if(!layout)return;
  applyView(layout.view);fillIndicatorForm();$('layoutName').value=layout.name;
  const ok=persistView();draw();set('layoutStatus','Loaded '+layout.name+(ok?'.':' for this session only.'));
});
$('deleteLayout').addEventListener('click',()=>{
  const i=selectedLayoutIndex();if(!workspace.layouts[i])return;
  const name=workspace.layouts[i].name;workspace.layouts.splice(i,1);const ok=saveWorkspace();renderLayoutOptions(i);set('layoutStatus','Deleted '+name+(ok?'.':' for this session only.'));
});
function pinnedSymbols(source=selected.source){return workspace.watch[source]||[];}
function toggleWatch(symbol,source=selected.source){
  if(!validWatchSymbol(symbol,source))return;
  const list=pinnedSymbols(source),i=list.indexOf(symbol);
  if(i>=0)list.splice(i,1);
  else if(list.length<MAX_WATCH)list.push(symbol);
  else{watchMessage='Watchlist limit reached (24 pinned markets). Unpin one first.';renderWatchStatus();if(page==='screener')set('screenStatus',watchMessage);return;}
  watchMessage='';saveWorkspace();renderControls();if(page==='screener')renderScreener();
}
function renderWatchStatus(){
  const pinned=pinnedSymbols().includes(selected.symbol);
  set('watchPin',pinned?'Unpin':'Pin');$('watchPin').setAttribute('aria-pressed',String(pinned));
  $('watchPin').title=(pinned?'Unpin ':'Pin ')+selected.symbol;
  const message=watchMessage||(!pinned?'Selected market is temporary. Pin to keep it.':'');
  set('watchStatus',message);$('watchStatus').hidden=!message;
}
$('watchPin').addEventListener('click',()=>toggleWatch(selected.symbol));
async function api(path,body){
  const options=body?{method:'POST',headers:{'Content-Type':'application/json','X-Terminal-Request':'1'},body:JSON.stringify(body)}:{cache:'no-store'};
  if(!body&&typeof AbortSignal!=='undefined'&&AbortSignal.timeout)options.signal=AbortSignal.timeout(path.startsWith('/api/state')?3000:15000);
  const response=await fetch(path,options);
  const text=await response.text();let data;
  try{data=JSON.parse(text);}catch{throw new Error('Local engine returned an invalid response');}
  if(!response.ok)throw new Error(data.error||'Local engine request failed');
  return data;
}
function isProtection(){return orderType==='stop_loss'||orderType==='trailing_stop';}
function bestBid(){return Number(state?.market.book.bids[0]?.price);}
function validProtectionValue(){
  const value=Number($('limitPrice').value);
  return orderType==='stop_loss'?value>0&&value<bestBid():value>=0.01&&value<=99.99;
}
function orderHint(){
  if(orderType==='stop_loss')return 'Sell when best bid reaches the stop. Fill price may differ.';
  if(orderType==='trailing_stop')return 'Follows the observed bid peak. Reserves assets until filled or cancelled.';
  return orderType==='limit'?'Limit orders reserve funds until filled or cancelled.':'Paper orders use current visible depth.';
}
function actionAvailability(){
  const fresh=online&&state?.fresh&&!busySelection;
  const limitUnavailable=orderType==='limit'&&(!state?.market.instrument?.limit||!(Number($('limitPrice').value)>0));
  const blocked=!fresh||busyMax||busyOrder||busyAuto||!!replay||archiveMode||!!state?.automation?.running||limitUnavailable||(isProtection()&&(!state?.market.instrument||!validProtectionValue()||side!=='sell'));
  $('submitOrder').disabled=blocked;
  $('maxQuantity').disabled=blocked;
  document.querySelectorAll('[data-percent]').forEach(b=>b.disabled=blocked);
  $('quantity').disabled=busyOrder;
  $('orderType').disabled=busyOrder; $('limitPrice').disabled=busyOrder;
  $('buySide').disabled=busyOrder||isProtection();$('sellSide').disabled=busyOrder;
  $('runTest').disabled=!online||busySelection||busyResearch||!((state?.market.research_bars??state?.market.candles.filter(c=>c.closed).length)>3);
  $('runOptimize').disabled=$('runTest').disabled;
  $('startAuto').disabled=!fresh||busyAuto||!!replay||archiveMode||!!state?.automation?.running||!!state?.account.open_orders?.length;
  $('stopAuto').disabled=busyAuto||!online||!state?.automation?.running;
  $('quickStop').disabled=$('stopAuto').disabled;
  $('replayToggle').disabled=busyAuto||busyOrder||archiveMode||!!state?.automation?.running||!state?.market.candles.length;
  $('historyToggle').disabled=!online||busySelection||busyOrder||archiveBusy||!!replay||!(state?.market.history_total??state?.market.candles.length);
  $('archiveOlder').disabled=archiveBusy||!archivePage?.has_older;
  $('archiveNewer').disabled=archiveBusy||!archivePage?.has_newer;
  $('archiveLatest').disabled=archiveBusy;
  $('historyDownload').disabled=!online||busySelection||historyControlBusy||state?.market.selection.source!=='binance'||!(state?.market.history_total??state?.market.research_bars)||historyActive();
  $('historyCancel').disabled=!online||busySelection||historyControlBusy||!historyActive();
  $('exportResults').disabled=!report;
  $('source').disabled=busySelection||busyOrder||busyAuto;
}
function mergeSnapshot(previous,data){
  const m=data.market;
  if(data.tail||data.same_fills){
    if(!previous||m.generation!==previous.market.generation)throw new Error('Market cache expired');
    if(data.tail){
      const old=previous.market.candles;
      if(m.history_revision!==previous.market.history_revision||!old.length||old.at(-1).time!==m.candles[0]?.time)
        throw new Error('Candle history changed');
      m.candles=old.slice(0,-1).concat(m.candles);
    }
    if(data.same_fills)data.account.fills=previous.account.fills;
  }
  return data;
}
async function poll(){
  const version=pollVersion;
  try{
    const m=state?.market;
    const cursor=online&&m?.history_revision!=null?'?generation='+m.generation+'&revision='+m.history_revision+'&fill='+state.fill_id:'';
    const data=await api('/api/state'+cursor);
    if(version===pollVersion&&!busySelection&&data.market.generation>=targetGeneration){
      const previousSource=selected.source;
      state=mergeSnapshot(state,data);online=true;notice();selected=data.market.selection;targetGeneration=0;
      if(previousSource!==selected.source)resetPerformance();
      if(lastGeneration!==data.market.generation){
        lastGeneration=data.market.generation;historyControlError="";resetSize(true);cachedFills=null;set('autoError','');offset=0;pointer=null;report=null;optimized=null;watchMessage='';setDrawingMode('pan');exitArchive();exitReplay();drawResearch();
        status('orderStatus',data.fresh?'Paper orders use current visible depth.':'Awaiting fresh market data');status('researchStatus','Configure and run a research replay.');
      }
      if(replay&&state.automation?.running)exitReplay();
      render();
      if(page==='performance'&&!document.hidden)loadPerformance();
      if(!document.hidden&&selected.source==='binance'&&Date.now()-screenRequested>(page==='screener'?30000:60000))loadScreener();
    }
  }catch(e){
    if(version!==pollVersion)return;
    online=false;targetGeneration=0;notice('Local engine unavailable. Start the Rust server and reload. '+e.message);
    $('status').className='health-status offline';set('status','Offline');set('timing','Last snapshot is not live');
    if(page==='performance'){renderPerformanceCurrent();set('performanceHistoryStatus','Engine offline · showing last retrieved history.');$('exportEquity').disabled=true;}
    actionAvailability();
  }finally{setTimeout(poll,!online||document.hidden?1000:page==='market'&&!replay?180:450);}
}
async function changeSelection(change){
  if(busySelection||busyOrder||busyAuto)return;
  busySelection=true;pollVersion++;actionAvailability();notice();
  const next={...selected,...change};if(next.source==='demo'&&!SYMBOLS.includes(next.symbol))next.symbol='BTCUSDT';
  try{
    const res=await api('/api/select',next);
    targetGeneration=res.generation;resetSize(true);$('limitPrice').value='';selected=next;screenRequested=0;resetPerformance();
    $('autoBanner').hidden=true;set('priceMove','Awaiting data');set('timing','Market update —');
    set('bookAge','—');set('frameTime','—');set('connectionDetail','Switching market');historyControlError='';state=null;report=null;optimized=null;watchMessage='';setDrawingMode('pan');exitArchive();exitReplay();pointer=null;offset=0;renderControls();estimate();draw();drawResearch();if(page==='screener')loadScreener();
    $('chartEmpty').hidden=false;set('chartEmpty','Waiting for candle history');set('status','Connecting');
    set('price','—');set('rangeHigh','—');set('rangeLow','—');set('spread','—');set('midPrice','—');set('bookSpread','Spread —');
    set('chartReadout','Waiting for selected market');$('asks').innerHTML='';$('bids').innerHTML='';$('marketTrades').innerHTML='';
    renderPerformanceCurrent();set('equity','—');set('cash','—');set('realized','—');set('fees','—');$('positions').innerHTML='';$('fills').innerHTML='';$('openOrders').innerHTML='';set('openOrderStatus','');set('orderCount','0');
    set('positionCount','0');set('fillCount','0');set('markCoverage','USDT · awaiting account');status('orderStatus','Awaiting fresh market data');status('researchStatus','Awaiting closed candles');
  }catch(e){notice(e.message);$('source').value=selected.source;}
  finally{busySelection=false;actionAvailability();}
}
function renderControls(){
  const ticks=selected.source==='binance'&&!screenData?.error?screenData:null;
  const pinned=pinnedSymbols(),key=selected.symbol+selected.interval+selected.source+(ticks?.updated_ms||'')+'|'+pinned.join(',');
  if($('watchlist').dataset.key!==key){
    $('watchlist').dataset.key=key;
    set('watchTime',ticks?.updated_ms?'24H · '+time(ticks.updated_ms).slice(0,5)+' UTC':'USDT');
    $('watchlist').innerHTML=[...new Set([...pinned,selected.symbol])].map(s=>{
      const code=asset(s),ticker=ticks?.rows.find(r=>r.symbol===s);
      const pct=Number(ticker?.priceChangePercent);
      const quote=ticker?'<span class="quote"><b>'+priceFmt(ticker.lastPrice)+'</b><small class="'+(pct>=0?'positive':'negative')+'">'+(pct>0?'+':'')+fmt(pct)+'%</small></span>':'';
      return '<button class="watch-row '+(s===selected.symbol?'active':'')+'" data-symbol="'+esc(s)+'"><span class="coin-icon" data-asset="'+esc(code)+'">'+esc(code.slice(0,3))+'</span><span class="coin-info"><b>'+esc(code)+'/USDT</b><small>'+esc(pinned.includes(s)?NAMES[code]||code:'Selected · not pinned')+'</small></span>'+quote+'</button>';
    }).join('');
    $('intervals').innerHTML=INTERVALS.map(i=>'<button class="'+(i===selected.interval?'active':'')+'" data-interval="'+i+'">'+i+'</button>').join('');
  }
  renderWatchStatus();$('source').value=selected.source;set('symbolTitle',asset(selected.symbol));const code=asset(selected.symbol);
  $('assetIcon').dataset.asset=code;set('assetIcon',code==='BTC'?'₿':code.slice(0,3));set('sizeHeading','Size ('+code+')');
  set('orderAsset',asset(selected.symbol));$('orderAsset').title=code;set('chartLabel',asset(selected.symbol)+' / USDT · '+selected.interval+(archiveMode?' · Archive':''));
  set('sourceDescription',selected.source==='demo'?'Synthetic demo':'Binance spot');
  set('accountMode',selected.source==='demo'?'DEMO ACCOUNT':'BINANCE PAPER');
  set('researchMarket',selected.symbol+' · '+selected.interval);
}
function renderBook(m){
  const bids=m.book.bids.slice(0,8),asks=m.book.asks.slice(0,8).reverse();
  const max=Math.max(1e-12,...bids.concat(asks).map(l=>Number(l.quantity)));
  const line=(l,kind)=>'<div class="order-row book-line"><div class="depth-bar '+kind+'" style="width:'+Math.min(100,Number(l.quantity)/max*100)+'%"></div><span class="'+(kind==='ask'?'negative':'positive')+'">'+priceFmt(l.price)+'</span><span>'+raw(l.quantity)+'</span></div>';
  $('asks').innerHTML=asks.map(l=>line(l,'ask')).join('');
  $('bids').innerHTML=bids.map(l=>line(l,'bid')).join('');
  const ask=Number(m.book.asks[0]?.price),bid=Number(m.book.bids[0]?.price);
  if(Number.isFinite(ask)&&Number.isFinite(bid)){
    const mid=(ask+bid)/2;
    set('midPrice',priceFmt(mid));set('bookSpread','Spread '+priceFmt(ask-bid));set('spread',fmt((ask-bid)/mid*100,3)+'%');
  }else{set('midPrice','—');set('bookSpread','Spread —');set('spread','—');}
  const bidSize=m.book.bids.reduce((sum,l)=>sum+Number(l.quantity),0),askSize=m.book.asks.reduce((sum,l)=>sum+Number(l.quantity),0);
  const ratio=bidSize+askSize>0?bidSize/(bidSize+askSize):0.5;
  $('bidRatio').style.width=(ratio*100)+'%';set('imbalanceText',bidSize+askSize>0?fmt(ratio*100,1)+'% bids / '+fmt((1-ratio)*100,1)+'% asks':'—');
  if(tradesView)$('marketTrades').innerHTML=m.trades.slice(0,16).map(t=>'<div class="trade-row"><span class="'+(t.sell?'negative':'positive')+'">'+priceFmt(t.price)+'</span><span>'+raw(t.quantity)+'</span><span>'+time(t.time)+'</span></div>').join('');
}
function table(headers,rows){return rows.length?'<table><thead><tr>'+headers.map(h=>'<th>'+h+'</th>').join('')+'</tr></thead><tbody>'+rows.map(r=>'<tr>'+r.map(c=>'<td>'+c+'</td>').join('')+'</tr>').join('')+'</tbody></table>':'<div class="empty">Nothing to display yet.</div>';}
function renderPortfolio(a){
  set('equity',fmt(a.equity));set('cash',fmt(a.available_cash??a.cash));signed('realized',a.realized);set('fees',fmt(a.fees));
  const positions=Object.entries(a.positions);set('positionCount',positions.length);set('fillCount',a.fills.length);
  const tracking=state.tracking||{};
  function feedStatus(symbol){
    if(!online)return 'stale';
    if(tracking[symbol])return tracking[symbol].status;
    return symbol===selected.symbol&&state.fresh?'live':'stale';
  }
  const live=positions.filter(([s])=>feedStatus(s)==='live').length;
  set('markCoverage',positions.length?live+'/'+positions.length+' positions live'+(live<positions.length?' · last marks for others':''):'USDT · no open positions');
  $('positions').innerHTML=table(['Asset','Quantity','Avg cost','Mark','Unrealized'],positions.map(([s,p])=>{
    const q=Number(p.quantity),c=Number(p.cost),mark=Number(p.mark),pnl=q*mark-c;const track=feedStatus(s),stale=track!=='live';
    return [esc(s),raw(q,8),priceFmt(c/q),priceFmt(mark)+(stale?' · last':' · live'),
      '<span class="'+(pnl>=0?'positive':'negative')+'">'+(pnl>0?'+':'')+fmt(pnl)+'</span>'];
  }));
  const orders=a.open_orders||[];
  set('orderCount',orders.length);
  const markup=table(['Market','Side / type','Price / trigger','Filled / total','Status',''],orders.map(o=>{
    const track=tracking[o.symbol], health=feedStatus(o.symbol);
    const p=o.protection;
    const active=health==='live'&&(track?(p?(track.market_ready??track.limit_ready):track.limit_ready):o.symbol===selected.symbol&&!!(p?state.market.instrument:state.market.instrument?.limit))&&!state.paper_error;
    const label=active?((p?(p.triggered?'Triggered · awaiting fill':'Armed'):'Working')+(track?.background?' · background':'')):
      health==='queued'?'Queued':health==='stale'&&track?'Stale':track?.status==='connecting'||track?.status==='syncing'||track?.status==='reconnecting'?'Syncing':'Paused';
    const filled=Number(o.quantity)-Number(o.remaining);
    const type=p?(p.kind==='trailing_stop'?'Trailing '+raw(p.percent,2)+'%':'Stop loss'):'Limit';
    const trigger=raw(o.price,8)+(p?.kind==='trailing_stop'?'<span class="muted order-peak">Peak '+raw(p.peak,8)+'</span>':'');
    return [esc(o.symbol),esc(o.side.toUpperCase())+' · '+esc(type),trigger,raw(filled,8)+' / '+raw(o.quantity,8),
      '<span class="'+(active?'positive':'')+'">'+esc(label+(!active&&p?.triggered?' · triggered':''))+'</span>',
      '<button class="tool danger cancel-order" type="button" data-cancel-id="'+esc(o.id)+'">Cancel</button>'];
  }));
  if($('openOrders').innerHTML!==markup)$('openOrders').innerHTML=markup;
  if(state?.paper_error)set('openOrderStatus',state.paper_error);
  if(cachedFills===a.fills)return;
  cachedFills=a.fills;
  $('fills').innerHTML=table(['UTC','Market','Side','Quantity','Avg fill','Fee','Realized'],a.fills.map(f=>[time(f.time),esc(f.symbol),'<span class="'+(f.side==='buy'?'positive':'negative')+'">'+esc(f.side.toUpperCase())+'</span>',raw(f.quantity,8),priceFmt(f.price),fmt(f.fee,4),fmt(f.realized)]));
}
function render(){
  if(!state)return;
  const m=state.market;renderControls();
  const historical=(replay||archiveMode)&&page==='market';
  const candles=archiveMode&&page==='market'?(archivePage?.bars||[]):replay&&page==='market'?replay.candles.slice(0,replay.index):m.candles,last=candles.at(-1);
  set('price',last?priceFmt(last.close):'—');
  if(last){const change=(last.close-last.open)/last.open*100; signed('priceMove',change,historical?(archiveMode?'% · Archive':'% · Replay'):state.fresh&&online?'% · '+selected.interval+' candle':'% · last candle');}else set('priceMove','Awaiting data');
  const lo=candles.length?Math.min(...candles.map(c=>c.low)):NaN,hi=candles.length?Math.max(...candles.map(c=>c.high)):NaN;
  set('rangeHigh',priceFmt(hi));set('rangeLow',priceFmt(lo));
  const ready=state.fresh&&online, feedName=m.selection.source==='demo'?'Demo':'Binance';
  $('status').className='health-status '+(ready?'ready':'offline');
  $('status').textContent=ready?'● '+feedName+' connected':(m.status==='ready'?'● Stale '+feedName+' data':'● '+feedName+' '+m.status);
  if(!busyOrder){
    const waiting='Awaiting fresh market data';
    if(!ready)status('orderStatus',waiting);
    else if($('orderStatus').textContent===waiting)status('orderStatus',orderHint());
  }
  set('timing',m.last_update_ms?('Last frame '+time(m.last_update_ms)+' UTC'):'Market update —');
  set('connectionDetail',m.detail);set('bookAge',state.book_age_ms==null?'—':state.book_age_ms+' ms');
  set('frameTime',m.last_update_ms?m.local_us+' µs':'—');set('feeRate',fmt(state.fee_bps/100,2)+'%');
  if(page==='market'){
    if(!historical){renderBook(m);estimate();}else set('spread','—');
    renderPortfolio(state.account);draw();
  }
  if(page==='performance')renderPerformanceCurrent();
  renderHistoryControls();
  renderAutomation();actionAvailability();
}
function estimate(){
  const meta=state?.market.instrument;
  const rules=orderType==='limit'?meta?.limit:meta;
  const priceTick=orderType==='stop_loss'?meta?.price_tick:meta?.limit?.price_tick;
  const tick=orderType==='trailing_stop'?'0.01':Number(priceTick)>0?String(priceTick):'any';
  $('limitPrice').step=tick;$('limitPrice').min=tick==='any'?'0.00000001':tick;$('limitPrice').max=orderType==='trailing_stop'?'99.99':'';
  set('quantityStep',rules?String(rules.quantity_step):'—');
  const cap=Math.min(Number(state?.max_order_notional??2500),Number(rules?.max_notional??Infinity));
  set('orderLimit',(rules?raw(rules.min_notional,8)+'–':'')+raw(cap,8)+' USDT');
  $('quantity').step=rules?String(rules.quantity_step):'any';
  $('quantity').min=rules?String(rules.quantity_step):'0.00000001';
  $('quantity').max=rules?String(rules.max_quantity):'1000000';
  const available=side==='buy'?(state?.account.available_cash??state?.account.cash):(state?.account.available_assets?.[selected.symbol]??state?.account.positions[selected.symbol]?.quantity??'0');
  set('availableLabel',side==='buy'?'Available USDT':'Available '+asset(selected.symbol));set('availableAmount',state?raw(available,8):'—');
  const q=Number($('quantity').value),levels=side==='buy'?state?.market.book.asks:state?.market.book.bids;
  set('estimatedFee','—');set('orderTotal','—');set('totalLabel',side==='buy'?'Est. cost':'Est. proceeds');set('orderValueLabel','Order value');
  if(isProtection()){
    set('orderValueLabel','Value at best bid');set('totalLabel','Reserved asset');
    if(!online||!state?.fresh||!rules||!(q>0&&bestBid()>0)){set('estimated','—');return;}
    set('estimated',fmt(q*bestBid())+' USDT');set('orderTotal',raw(q,8)+' '+asset(selected.symbol));return;
  }
  if(orderType==='limit'){
    const p=Number($('limitPrice').value);
    set('totalLabel',side==='buy'?'Max reserved':'Min proceeds');
    if(!online||!state?.fresh||!rules||!(q>0&&p>0)){set('estimated','—');return;}
    const total=q*p,fee=total*state.fee_bps/10000;
    set('estimated',fmt(total)+' USDT');set('estimatedFee',raw(fee,8)+' USDT');
    set('orderTotal',fmt(side==='buy'?total+fee:total-fee)+' USDT');return;
  }
  if(!online||!state?.fresh||!levels||!q||q<=0){set('estimated','—');return;}
  let remaining=q,total=0;
  for(const l of levels){const take=Math.min(remaining,Number(l.quantity));total+=take*Number(l.price);remaining-=take;if(remaining<=1e-10)break;}
  set('estimated',remaining>1e-10?'Insufficient depth':fmt(total)+' USDT');
  if(remaining<=1e-10){
    const fee=total*state.fee_bps/10000;
    set('estimatedFee',raw(fee,8)+' USDT');
    set('orderTotal',fmt(side==='buy'?total+fee:total-fee)+' USDT');
  }
}
$('watchlist').addEventListener('click',e=>{const b=e.target.closest('[data-symbol]');if(b)changeSelection({symbol:b.dataset.symbol});});
$('intervals').addEventListener('click',e=>{const b=e.target.closest('[data-interval]');if(b)changeSelection({interval:b.dataset.interval});});
$('source').addEventListener('change',e=>changeSelection({source:e.target.value}));
document.querySelectorAll('.nav').forEach(b=>b.addEventListener('click',()=>{
  page=b.dataset.page;document.querySelectorAll('.nav').forEach(x=>x.classList.toggle('active',x===b));
  showPage(b.dataset.page);
}));
function showPage(next){
  page=next;document.querySelectorAll('.nav').forEach(x=>x.classList.toggle('active',x.dataset.page===page));
  for(const name of ['market','research','screener','automation','performance'])$(name+'Page').hidden=name!==page;
  if(page!=='market')setDrawingMode('pan');
  if(page!=='market'&&replay)exitReplay();
  if(page!=='market'&&archiveMode)exitArchive();
  if(page==='screener')loadScreener();
  if(page==='performance'){renderPerformanceHistory();loadPerformance(true);}
  render();
  requestAnimationFrame(()=>{draw();drawResearch();drawPerformance();});
}
async function loadScreener(){
  if(selected.source!=='binance'){set('screenStatus','Switch to Binance public for real market statistics.');$('screenResults').innerHTML='';return;}
  if(screenBusy)return;
  screenBusy=true;screenRequested=Date.now();$('refreshScreen').disabled=true;set('screenStatus','Loading public 24-hour data…');
  try{screenData=await api('/api/screener');renderControls();if(page==='screener')renderScreener();}
  catch(e){screenData=null;renderControls();$('screenResults').innerHTML='';set('screenStatus',e.message);}
  finally{screenBusy=false;$('refreshScreen').disabled=false;}
}
function renderScreener(){
  if(!screenData||selected.source!=='binance')return;
  const q=$('screenSearch').value.toUpperCase().trim(),sort=$('screenSort').value;
  let rows=screenData.rows.filter(r=>r.symbol.includes(q));
  const score=(a,b)=>sort==='symbol'?a.symbol.localeCompare(b.symbol):sort==='gainers'?Number(b.priceChangePercent)-Number(a.priceChangePercent):sort==='losers'?Number(a.priceChangePercent)-Number(b.priceChangePercent):Number(b.quoteVolume)-Number(a.quoteVolume);
  rows=rows.slice().sort(score);
  set('screenStatus',screenData.error?screenData.error+(screenData.updated_ms?' · Last known snapshot':''):rows.length+' markets · '+(screenData.updated_ms?time(screenData.updated_ms)+' UTC':'no data'));
  $('screenResults').innerHTML=table(['Watch','Pair','Last price','24h change','24h high','24h low','Quote volume (USDT)'],rows.map(r=>[
    '<button type="button" class="screen-pin" data-pin-symbol="'+esc(r.symbol)+'" aria-pressed="'+String(pinnedSymbols('binance').includes(r.symbol))+'" aria-label="'+(pinnedSymbols('binance').includes(r.symbol)?'Unpin ':'Pin ')+esc(r.symbol)+'">'+(pinnedSymbols('binance').includes(r.symbol)?'★':'☆')+'</button>',
    '<button class="screen-symbol" data-screen-symbol="'+esc(r.symbol)+'">'+esc(r.symbol)+'</button>',priceFmt(r.lastPrice),
    '<span class="'+(Number(r.priceChangePercent)>=0?'positive':'negative')+'">'+fmt(r.priceChangePercent)+'%</span>',priceFmt(r.highPrice),priceFmt(r.lowPrice),fmt(r.quoteVolume,0)]));
}
$('refreshScreen').addEventListener('click',loadScreener);$('screenSearch').addEventListener('input',renderScreener);$('screenSort').addEventListener('change',renderScreener);
$('screenResults').addEventListener('click',async e=>{const pin=e.target.closest('[data-pin-symbol]');if(pin){if(selected.source==='binance')toggleWatch(pin.dataset.pinSymbol,'binance');return;}const b=e.target.closest('[data-screen-symbol]');if(b){await changeSelection({source:'binance',symbol:b.dataset.screenSymbol});showPage('market');}});
const performanceColors=['#5d8fd7','#a698ff','#30d5ac','#f0b86a','#ff7189','#8ea8bd','#6c77c7'];
function portfolioMetric(name,value,detail='',kind='',primary=false){
  return '<div class="'+(primary?'primary-metric':'')+'"><span>'+esc(name)+'</span><strong class="'+kind+'">'+esc(value)+'</strong>'+(detail?'<small>'+esc(detail)+'</small>':'')+'</div>';
}
const signedNumber=(v,suffix='')=>(v>0?'+':'')+fmt(v)+suffix;
function renderPerformanceCurrent(){
  set('performanceAccount',selected.source==='demo'?'DEMO ACCOUNT':'BINANCE PAPER');
  if(!state){
    $('performanceCurrent').innerHTML='<div class="empty">Waiting for account state.</div>';
    $('performancePositions').innerHTML='';$('performanceAllocation').innerHTML='';
    set('performanceCoverage','Waiting for account marks.');return;
  }
  const a=state.account,positions=Object.entries(a.positions),equity=Number(a.equity),cash=Number(a.cash),available=Number(a.available_cash??a.cash),initial=Number(state.initial_cash??performanceData?.initial_cash);
  const total=equity-initial,unrealized=positions.reduce((sum,[,p])=>sum+Number(p.quantity)*Number(p.mark)-Number(p.cost),0);
  const live=s=>online&&(state.tracking?.[s]?.status==='live'||(!state.tracking?.[s]&&s===selected.symbol&&state.fresh));
  const coverage=positions.filter(([s])=>live(s)).length;
  const sign=n=>n>0?'positive':n<0?'negative':'',val=n=>fmt(n)+' USDT';
  const metrics=[
    portfolioMetric('Estimated equity',val(equity),'Includes reserved balances', '',true),
    portfolioMetric('Total P&L',Number.isFinite(total)?signedNumber(total,' USDT'):'—',Number.isFinite(initial)?'Since '+fmt(initial,0)+' USDT starting balance':'',sign(total),true),
    portfolioMetric('Total return',initial>0?signedNumber(total/initial*100,'%'):'—','Since account creation',sign(total)),
    portfolioMetric('Cash',val(cash),val(available)+' available · '+val(cash-available)+' reserved'),
    portfolioMetric('Held asset value',val(equity-cash)),
    portfolioMetric('Realized P&L',signedNumber(Number(a.realized),' USDT'),'',sign(Number(a.realized))),
    portfolioMetric('Unrealized P&L',signedNumber(unrealized,' USDT'),'',sign(unrealized)),
    portfolioMetric('Simulated fees',val(a.fees))
  ].join('');
  if($('performanceCurrent').innerHTML!==metrics)$('performanceCurrent').innerHTML=metrics;
  set('performanceCoverage',!online?'Engine offline · last account snapshot':positions.length?coverage+'/'+positions.length+' held assets fully marked'+(coverage<positions.length?' · equity includes stale marks':' · fresh depth midpoints'):'Cash only · no held assets to mark');
  const assets=[{symbol:'USDT',quantity:cash,value:cash,pnl:null,mark:'Cash',status:'Cash',color:performanceColors[0]},...positions.map(([s,p],i)=>({symbol:s,quantity:Number(p.quantity),value:Number(p.quantity)*Number(p.mark),pnl:Number(p.quantity)*Number(p.mark)-Number(p.cost),mark:priceFmt(p.mark),status:live(s)?'Live':'Last mark',color:performanceColors[1+i%(performanceColors.length-1)]}))]
    .sort((a,b)=>b.value-a.value);
  const allocation=assets.filter(a=>equity>0&&a.value>0).map(a=>'<i style="width:'+Math.min(100,a.value/equity*100)+'%;background:'+a.color+'" title="'+esc(a.symbol)+' '+fmt(a.value/equity*100,1)+'%"></i>').join('');
  if($('performanceAllocation').innerHTML!==allocation)$('performanceAllocation').innerHTML=allocation;
  const rows=table(['Asset','Quantity','Mark','Value (USDT)','Allocation','Unrealized P&L','Valuation'],assets.map(a=>[
    '<i class="allocation-dot" style="background:'+a.color+'"></i>'+esc(a.symbol),raw(a.quantity,8),a.mark,fmt(a.value),equity>0?fmt(a.value/equity*100,1)+'%':'—',
    a.pnl==null?'—':'<span class="'+sign(a.pnl)+'">'+signedNumber(a.pnl)+'</span>',esc(a.status)]));
  if($('performancePositions').innerHTML!==rows)$('performancePositions').innerHTML=rows;
}
function resetPerformance(){
  performanceVersion++;performanceData=null;performanceRequested=0;performanceBusy=false;performancePointer=null;
  renderPerformanceHistory();
}
function historyPath(source,range,full=false){return '/api/portfolio?source='+source+'&range='+range+(full?'&full=true':'');}
async function loadPerformance(force=false){
  if(!online||!state||busySelection||page!=='performance'||(!force&&(performanceBusy||Date.now()-performanceRequested<10000)))return;
  const source=selected.source,range=performanceRange,version=++performanceVersion;
  performanceBusy=true;performanceRequested=Date.now();
  if(!performanceData)set('performanceHistoryStatus','Loading local equity history…');
  try{
    const view=await api(historyPath(source,range));
    if(version!==performanceVersion||selected.source!==source||performanceRange!==range)return;
    if(view.source!==source||view.range!==range)throw new Error('Equity history source or range changed');
    performanceData=view;renderPerformanceHistory();renderPerformanceCurrent();
  }catch(e){
    if(version===performanceVersion){set('performanceHistoryStatus','Could not load equity history: '+e.message);$('exportEquity').disabled=true;}
  }finally{if(version===performanceVersion)performanceBusy=false;}
}
function timeUtc(t){return new Date(t).toISOString().slice(0,19).replace('T',' ')+' UTC';}
function renderPerformanceHistory(){
  const d=performanceData?.source===selected.source&&performanceData.range===performanceRange?performanceData:null;
  set('performanceReturn',d?.period_return_pct!=null?signedNumber(Number(d.period_return_pct),'%'):'—');
  $('performanceReturn').classList.toggle('positive',Number(d?.period_return_pct)>0);
  $('performanceReturn').classList.toggle('negative',Number(d?.period_return_pct)<0);
  set('performanceDrawdown',d?.max_drawdown_pct!=null?fmt(d.max_drawdown_pct)+'%':'—');
  set('performanceSamples',d?d.complete_samples.toLocaleString('en-US')+' / '+d.samples.toLocaleString('en-US'):'—');
  $('performanceEmpty').hidden=!!d?.points?.length;
  $('exportEquity').disabled=!d?.samples||!online||performanceExportBusy;
  if(!d){set('performanceHistoryStatus','History starts with the first recorded observation.');set('performanceReadout','Awaiting history');}
  else {
    const window=d.first_complete_ms!=null?'Observed '+timeUtc(d.first_complete_ms)+' – '+timeUtc(d.last_complete_ms)+'. ':'No fully marked observations in this range. ';
    const saved=d.saved_at!=null?'Saved through '+timeUtc(d.saved_at)+'. ':'Not checkpointed yet. ';
    set('performanceHistoryStatus',(d.error?d.error+' · ':'')+window+saved+'10s samples for 2h; 5m retained observations up to 30d. Returns/drawdown use fully marked retained samples; chart may be condensed.');
    const last=d.latest;set('performanceReadout',last?timeUtc(last.time)+' · '+fmt(last.equity)+' USDT · '+(last.live_positions===last.positions?'Fully marked':'Incomplete marks'):'No equity observations in this range.');
  }
  drawPerformance();
}
document.querySelectorAll('[data-equity-range]').forEach(b=>b.addEventListener('click',()=>choosePerformanceRange(b.dataset.equityRange)));
function choosePerformanceRange(range){
  if(!['1h','24h','7d','30d'].includes(range)||performanceRange===range)return;
  performanceRange=range;
  document.querySelectorAll('[data-equity-range]').forEach(b=>{b.classList.toggle('active',b.dataset.equityRange===range);b.setAttribute('aria-pressed',String(b.dataset.equityRange===range));});
  resetPerformance();loadPerformance(true);
}
$('exportEquity').addEventListener('click',async()=>{
  if(!performanceData?.samples||!online||performanceExportBusy)return;
  performanceExportBusy=true;$('exportEquity').disabled=true;
  const source=selected.source,range=performanceRange;
  try{
    const view=await api(historyPath(source,range,true));
    if(selected.source!==source||performanceRange!==range||view.source!==source||view.range!==range)return;
    const rows=['time_utc,source,equity_usdt,cash_usdt,realized_usdt,fees_usdt,live_positions,positions,interval_ms,gap_before',
      ...view.points.map(p=>[new Date(p.time).toISOString(),source,p.equity,p.cash,p.realized,p.fees,p.live_positions,p.positions,p.interval_ms,p.gap_before].join(','))];
    const blob=new Blob([rows.join('\n')],{type:'text/csv'});const url=URL.createObjectURL(blob);
    const a=document.createElement('a');a.href=url;a.download='paper-equity-'+source+'-'+range+'.csv';a.click();URL.revokeObjectURL(url);
  }catch(e){if(selected.source===source&&performanceRange===range)set('performanceHistoryStatus','Could not export equity history: '+e.message);}
  finally{performanceExportBusy=false;$('exportEquity').disabled=!online||!performanceData?.samples;}
});
function portfolioTab(tab){
  document.querySelectorAll('[data-tab]').forEach(x=>x.classList.toggle('active',x.dataset.tab===tab));
  ['positions','orders','fills'].forEach(id=>$(id).hidden=id!==tab);
}
document.querySelectorAll('[data-tab]').forEach(b=>b.addEventListener('click',()=>portfolioTab(b.dataset.tab)));
$('openOrders').addEventListener('click',async e=>{
  const button=e.target.closest('[data-cancel-id]');
  if(!button||!online||!state||busyOrder||busySelection)return;
  busyOrder=true;actionAvailability();
  try{
    const order=await api('/api/paper/cancel',{id:Number(button.dataset.cancelId),generation:state.market.generation});
    status('openOrderStatus','Cancelled #'+order.id+' · remaining reserve released.','success');
  }catch(e){status('openOrderStatus',e.message,'error');}
  finally{busyOrder=false;actionAvailability();}
});
function resetSize(clear=false){
  sizeVersion++;maxInput=null;
  if(clear)$('quantity').value='';
  $('maxQuantity').classList.toggle('active',false);
  document.querySelectorAll('[data-percent]').forEach(b=>b.classList.toggle('active',false));
}
function updateOrderLabel(){set('submitOrder',isProtection()?(orderType==='stop_loss'?'Place stop loss':'Place trailing stop'):orderType==='limit'?'Place '+side+' limit':'Simulate '+side);}
function pickOrderType(next){
  orderType=['limit','stop_loss','trailing_stop'].includes(next)?next:'market';
  $('orderType').value=orderType;$('limitPriceRow').hidden=orderType==='market';
  $('limitPrice').required=orderType!=='market';$('limitPrice').value='';
  set('priceFieldLabel',orderType==='trailing_stop'?'Trail distance (%)':orderType==='stop_loss'?'Stop price (USDT)':'Limit price (USDT)');
  $('limitPrice').placeholder=orderType==='trailing_stop'?'e.g. 2.00':'Price';
  resetSize(true);if(isProtection())pickSide('sell');updateOrderLabel();estimate();actionAvailability();
  status('orderStatus',orderHint());
}
$('orderType').addEventListener('change',e=>pickOrderType(e.target.value));
$('limitPrice').addEventListener('input',()=>{resetSize();estimate();actionAvailability();});
function pickSide(next){
  if(isProtection()&&next==='buy')return;
  if(side!==next)resetSize(maxInput!=null);
  side=next;const buy=side==='buy';
  $('buySide').classList.toggle('active',buy);$('sellSide').classList.toggle('active',!buy);
  $('buySide').setAttribute('aria-pressed',String(buy));$('sellSide').setAttribute('aria-pressed',String(!buy));
  $('submitOrder').className='primary '+side;updateOrderLabel();estimate();
  status('orderStatus',state?.fresh?orderHint():'Awaiting fresh market data');
}
$('buySide').addEventListener('click',()=>pickSide('buy'));
$('sellSide').addEventListener('click',()=>pickSide('sell'));
$('quantity').addEventListener('input',()=>{resetSize();estimate();});
async function sizeOrder(percent){
  if(busyMax||!state?.fresh||!online||busySelection||replay||archiveMode||state.automation?.running)return;
  resetSize();busyMax=true;actionAvailability();
  const generation=state.market.generation,requestedSide=side,version=sizeVersion;
  try{
    const result=await api('/api/paper/max',{side:requestedSide,generation,percent,...(orderType==='limit'?{limit_price:$('limitPrice').value}:isProtection()?{protective:true}:{})});
    if(version!==sizeVersion||state?.market.generation!==generation||replay||archiveMode||!state.fresh||!online)return;
    const value=String(result.quantity);
    $('quantity').value=value==='0'?'':value;estimate();
    if(value==='0'){status('orderStatus','No permitted size (balance, liquidity or minimum order value).');return;}
    maxInput=$('quantity').value;
    $('maxQuantity').classList.toggle('active',percent===100);
    document.querySelectorAll('[data-percent]').forEach(b=>b.classList.toggle('active',Number(b.dataset.percent)===percent));
    status('orderStatus',percent+'% of permitted size. Quantity may decrease before submission.');
  }catch(e){if(version===sizeVersion)status('orderStatus',e.message,'error');}
  finally{busyMax=false;actionAvailability();}
}
$('maxQuantity').addEventListener('click',()=>sizeOrder(100));
document.querySelectorAll('[data-percent]').forEach(b=>b.addEventListener('click',()=>sizeOrder(Number(b.dataset.percent))));
$('orderForm').addEventListener('submit',async e=>{
  e.preventDefault();if(busyMax||busyOrder||!state?.fresh||!online||busySelection||replay||archiveMode||state.automation?.running)return;
  busyOrder=true;actionAvailability();status('orderStatus','Simulating against the current depth snapshot…');
  const generation=state.market.generation;
  try{
    if(isProtection()){
      const order=await api('/api/paper/protection',{side:'sell',kind:orderType,quantity:$('quantity').value,value:$('limitPrice').value,use_max:maxInput===$('quantity').value,generation});
      if(state?.market.generation===generation){resetSize(true);estimate();portfolioTab('orders');status('orderStatus','Protective order #'+order.id+' accepted. See Open orders.','success');}
      return;
    }
    if(orderType==='limit'){
      const order=await api('/api/paper/limit',{side,quantity:$('quantity').value,price:$('limitPrice').value,use_max:maxInput===$('quantity').value,generation});
      if(state?.market.generation===generation){resetSize(true);estimate();portfolioTab('orders');status('orderStatus','Limit #'+order.id+' accepted. See Open orders and Fill history.','success');}
      return;
    }
    const fill=await api('/api/paper/orders',{side,quantity:$('quantity').value,use_max:maxInput===$('quantity').value,generation});if(state?.market.generation===generation){resetSize(true);estimate();status('orderStatus','Filled '+raw(fill.quantity,8)+' '+asset(fill.symbol)+' at '+priceFmt(fill.price)+' USDT (simulated).','success');}}
  catch(e){status('orderStatus',e.message,'error');}finally{busyOrder=false;actionAvailability();}
});
function ruleFields(auto=false){
  const val=(normal,alternate)=>$(auto?alternate:normal).value;
  return {strategy:val('strategy','autoStrategy')||'sma',fast:Number(val('fast','autoFast')),slow:Number(val('slow','autoSlow')),
    allocation_pct:Number(val('allocation','autoAllocation')||100),stop_loss_pct:Number(val('stopLoss','autoStop')||0),take_profit_pct:Number(val('takeProfit','autoTake')||0)};
}
function researchParams(){const lookback=Number($('researchLookback').value);return {generation:state.market.generation,...(lookback>0?{lookback_bars:lookback}:{}),...ruleFields(),capital:Number($('capital').value),fee_bps:Number($('feeBps').value),slippage_bps:Number($('slippageBps').value)};}
async function runResearch(optimize=false){
  if(busyResearch||!state||!online||busySelection)return;
  busyResearch=true;actionAvailability();status('researchStatus',optimize?'Testing training parameter grid…':'Running…');
  const request=researchParams();
  try{
    const result=await api(optimize?'/api/optimize':'/api/backtest',request);
    if(state?.market.generation===request.generation){
      optimized=optimize?result:null;report=optimize?result.holdout:result;
      status('researchStatus',optimize?'Unseen holdout evaluated: '+result.holdout_bars+' bars.':'Evaluated '+result.bars+' closed bars.','success');drawResearch();
    }
  }catch(e){status('researchStatus',e.message,'error');}finally{busyResearch=false;actionAvailability();}
}
$('researchForm').addEventListener('submit',e=>{e.preventDefault();return runResearch(false);});
$('runOptimize').addEventListener('click',()=>runResearch(true));
$('strategy').addEventListener('change',()=>{
  const kind=$('strategy').value;
  set('fastLabel',kind==='rsi'?'Entry RSI threshold':kind==='breakout'?'Exit lookback':'Fast period');
  set('slowLabel',kind==='rsi'?'Exit RSI threshold':kind==='breakout'?'Entry lookback':'Slow period');
  $('fast').value=kind==='rsi'?'30':'10';$('slow').value=kind==='rsi'?'70':'30';
});
$('autoStrategy').addEventListener('change',()=>{
  const kind=$('autoStrategy').value;
  set('autoFastLabel',kind==='rsi'?'Entry RSI threshold':kind==='breakout'?'Exit lookback':'Fast period');
  set('autoSlowLabel',kind==='rsi'?'Exit RSI threshold':kind==='breakout'?'Entry lookback':'Slow period');
  $('autoFast').value=kind==='rsi'?'30':'10';$('autoSlow').value=kind==='rsi'?'70':'30';
});
function displayAuto(a){
  $('autoBanner').hidden=!a?.running;
  if(a?.running)set('runningText','Paper strategy · '+a.market+' · '+a.message);
  if(page!=='automation')return;
  set('autoBadge',a?.running?'RUNNING · PAPER':'STOPPED');
  document.querySelectorAll('#autoForm input,#autoForm select').forEach(f=>f.disabled=!!a?.running||busyAuto);
  if(!busyAuto)status('autoStatus',a?.message||'Not running.');
  $('autoMetrics').innerHTML='<div><span>Market</span><strong>'+esc(a?.market||'—')+'</strong></div><div><span>Strategy</span><strong>'+esc((a?.rules?.strategy||'—').toUpperCase())+'</strong></div><div><span>Simulated executions</span><strong>'+Number(a?.executions||0)+'</strong></div><div><span>Last closed candle</span><strong>'+(a?.last_candle?time(a.last_candle):'—')+'</strong></div>'+
    '<div><span>Session P&amp;L</span><strong>'+fmt(a?.session_pnl||0)+'</strong></div><div><span>Loss limit</span><strong>'+(Number(a?.loss_limit)>0?fmt(a.loss_limit):'Off')+'</strong></div>'+
    '<div><span>Parameters</span><strong>'+(a?.rules?Number(a.rules.fast)+' / '+Number(a.rules.slow):'—')+'</strong></div><div><span>Buy sizing</span><strong>'+(a?.rules?fmt(a.rules.allocation_pct,1)+'%':'—')+'</strong></div>';
}
function renderAutomation(){
  set('researchBarCount',String(state?.market.research_bars??state?.market.candles.filter(c=>c.closed).length??0));
  displayAuto(state?.automation);
  if(page!=='automation')return;
  $('autoFills').innerHTML=table(['UTC','Market','Side','Size','Fill price'],(state?.account.fills||[]).slice(0,25).map(f=>[time(f.time),esc(f.symbol),esc(f.side),raw(f.quantity,8),priceFmt(f.price)]));
}
$('autoForm').addEventListener('submit',async e=>{
  e.preventDefault();if(!state?.fresh||busyAuto||replay||archiveMode||state.automation?.running)return;
  set('autoError','');busyAuto=true;actionAvailability();status('autoStatus','Starting simulated strategy…');
  try{const a=await api('/api/automation/start',{generation:state.market.generation,...ruleFields(true),loss_limit:$('lossLimit').value||'0'});if(state)state.automation=a;busyAuto=false;displayAuto(a);}
  catch(e){set('autoError',e.message);}
  finally{busyAuto=false;actionAvailability();}
});
async function stopStrategy(){
  set('autoError','');
  if(busyAuto)return;busyAuto=true;actionAvailability();
  try{const a=await api('/api/automation/stop',{});if(state)state.automation=a;busyAuto=false;displayAuto(a);}
  catch(e){set('autoError',e.message);showPage('automation');}
  finally{busyAuto=false;actionAvailability();}
}
$('stopAuto').addEventListener('click',stopStrategy);
$('quickStop').addEventListener('click',stopStrategy);
$('exportResults').addEventListener('click',()=>{
  if(!report)return;
  const rows=['time_utc,side,price,quantity,fee,pnl',...(report.fills||[]).map(f=>[new Date(f.time).toISOString(),f.side,f.price,f.quantity,f.fee,f.pnl].join(','))];
  const blob=new Blob([rows.join('\n')],{type:'text/csv'});const url=URL.createObjectURL(blob);
  const a=document.createElement('a');a.href=url;a.download='paper-backtest-'+selected.symbol+'.csv';a.click();URL.revokeObjectURL(url);
});
function switchBook(trades){
  tradesView=trades;
  $('depth').hidden=trades;$('tape').hidden=!trades;
  $('showBook').classList.toggle('active',!trades);$('showTape').classList.toggle('active',trades);
  $('showBook').setAttribute('aria-pressed',String(!trades));$('showTape').setAttribute('aria-pressed',String(trades));
  set('bookKind',trades?'UTC':'L2');
  if(state)renderBook(state.market);
}
$('showBook').addEventListener('click',()=>switchBook(false));
$('showTape').addEventListener('click',()=>switchBook(true));
function expandChart(){
  setExpanded(!fullChart);persistView();requestAnimationFrame(draw);
}
$('expandChart').addEventListener('click',expandChart);
document.addEventListener?.('keydown',e=>{
  if(e.key==='Escape'){
    if($('chartSettings').open)return;
    if($('studyMenu').open)$('studyMenu').open=false;
    else if(drawingMode!=='pan'){setDrawingMode('pan');draw();}
    else if(fullChart)expandChart();
    else if(replay){exitReplay();render();}
    else if(archiveMode){exitArchive();render();}
  }
});
document.addEventListener?.('pointerdown',e=>{
  if(!$('studyMenu').contains(e.target))$('studyMenu').open=false;
});
function historyActive(){return ['queued','running'].includes(state?.market.history_job?.phase);}
function historyTime(t){return new Date(t).toISOString().slice(0,16).replace('T',' ')+' UTC';}
function renderHistoryControls(){
  const m=state?.market,continuous=m?.research_bars??m?.candles.filter(c=>c.closed).length??0,total=m?.history_total??continuous;
  set('historyCoverage',!m?'Awaiting candle history.':selected.source==='demo'?'Synthetic demo · '+continuous.toLocaleString('en-US')+' closed candles. Public downloads disabled.':continuous.toLocaleString('en-US')+' continuous / '+total.toLocaleString('en-US')+' cached closed candles'+(m.research_start!=null?' · from '+historyTime(m.research_start):'')+(m.history_latest!=null?' to '+historyTime(m.history_latest):'')+(total>continuous?' · older segment separated by missing candles':''));
  const p=m?.history_job;
  set('historyJobStatus',historyControlError||(!m?'Waiting for selected market.':selected.source==='demo'?'Switch to Binance public to download real history.':p?(p.automatic?'Repair · ':'')+p.message+(p.pages?' · '+p.pages+' pages / '+p.received.toLocaleString('en-US')+' received':''):'Download older public candles on demand.'));
  renderArchiveControls();
}
async function controlHistory(cancel=false){
  if(!state||!online||busySelection||historyControlBusy)return;
  const generation=state.market.generation;historyControlBusy=true;historyControlError="";actionAvailability();
  try{
    const result=await api('/api/history/'+(cancel?'cancel':'start'),cancel?{generation}:{generation,target:Number($('historyTarget').value)||50000});
    if(state?.market.generation===generation){state.market.history_job=result;renderHistoryControls();}
  }catch(e){if(state?.market.generation===generation){historyControlError=e.message;renderHistoryControls();}}
  finally{historyControlBusy=false;actionAvailability();}
}
$('historyDownload').addEventListener('click',()=>controlHistory(false));
$('historyCancel').addEventListener('click',()=>controlHistory(true));
function renderArchiveControls(){
  $('archiveTools').hidden=!archiveMode;
  $('historyToggle').classList.toggle('active',archiveMode);
  $('historyToggle').setAttribute('aria-pressed',String(archiveMode));
  if(!archiveMode)return;
  const b=archivePage?.bars||[];
  set('archiveLabel',archiveBusy?'Loading closed candles…':archiveError|| (b.length?historyTime(b[0].time)+' – '+historyTime(b.at(-1).time)+' · '+b.length+' candles'+(archivePage.gap_before||archivePage.gap_after?' · gap beside this segment':''):'No cached candles in this range'));
}
function exitArchive(){
  setDrawingMode('pan');archiveVersion++;archiveMode=false;archiveBusy=false;archivePage=null;archiveError="";offset=0;pointer=null;
  $('marketPage').classList.toggle('replaying',!!replay);renderArchiveControls();
}
async function loadArchive(direction='latest'){
  if(!state||!online||busySelection||busyOrder||archiveBusy||replay)return;
  const generation=state.market.generation,version=++archiveVersion;
  const prior=archivePage?.bars||[];
  if(direction==='older'&&(!archivePage?.has_older||!prior.length))return;
  if(direction==='newer'&&(!archivePage?.has_newer||!prior.length))return;
  const cursor=direction==='older'?'&before='+prior[0].time:direction==='newer'?'&after='+prior.at(-1).time:'';
  if(!archiveMode){resetSize(true);archiveMode=true;archivePage=null;offset=0;pointer=null;}
  setDrawingMode('pan');archiveBusy=true;archiveError='';$('marketPage').classList.toggle('replaying',true);renderArchiveControls();actionAvailability();render();
  try{
    const result=await api('/api/history/page?generation='+generation+cursor);
    if(version!==archiveVersion||state?.market.generation!==generation||!archiveMode)return;
    if(result.generation!==generation||result.selection?.symbol!==selected.symbol||result.selection?.source!==selected.source||result.selection?.interval!==selected.interval)throw new Error('History selection changed');
    archivePage=result;offset=0;pointer=null;
  }catch(e){if(version===archiveVersion){archiveError=e.message;}}
  finally{if(version===archiveVersion){archiveBusy=false;renderArchiveControls();actionAvailability();render();}}
}
$('historyToggle').addEventListener('click',()=>{if(archiveMode){exitArchive();render();}else loadArchive();});
$('archiveOlder').addEventListener('click',()=>loadArchive('older'));
$('archiveNewer').addEventListener('click',()=>loadArchive('newer'));
$('archiveLatest').addEventListener('click',()=>loadArchive());
$('archiveLive').addEventListener('click',()=>{exitArchive();render();});
$('archiveDownload').addEventListener('click',()=>showPage('research'));
function exitReplay(){
  setDrawingMode('pan');  $('marketPage').classList.toggle('replaying',false);$('replayTools').hidden=true;
  $('replayToggle').classList.toggle('active',false);offset=0;
  replay=null;$('replaySlider').hidden=true;$('replayStep').disabled=true;set('replayToggle','Replay');set('replayLabel','');
}
function updateReplay(){
  $('marketPage').classList.toggle('replaying',true);$('replayTools').hidden=false;
  $('replayToggle').classList.toggle('active',true);
  $('replaySlider').value=String(replay.index);set('replayLabel','Replay · '+new Date(replay.candles[replay.index-1].time).toISOString().slice(0,16).replace('T',' ')+' UTC');$('replayStep').disabled=replay.index>=replay.candles.length;offset=0;render();
}
$('replayToggle').addEventListener('click',()=>{
  if(replay){exitReplay();render();return;}
  if(state?.automation?.running||archiveMode)return;
  resetSize(true);
  const candles=(state?.market.candles||[]).filter(c=>c.closed).map(c=>({...c}));
  if(!candles.length)return;
  setDrawingMode('pan');replay={candles,index:Math.min(60,candles.length)};$('replaySlider').hidden=false;$('replaySlider').min='1';$('replaySlider').max=String(candles.length);set('replayToggle','Exit replay');updateReplay();
});
$('replayStep').addEventListener('click',()=>{if(replay){replay.index=Math.min(replay.candles.length,replay.index+1);updateReplay();}});
$('replaySlider').addEventListener('input',()=>{if(replay){replay.index=Math.min(replay.candles.length,Math.max(1,Number($('replaySlider').value)));updateReplay();}});
function savedDrawings(){return workspace.drawings[scopedDrawingKey()]||[];}
function setDrawingMode(mode){
  drawingMode=['level','trend','fib'].includes(mode)&&!replay?mode:'pan';drawingAnchor=null;drawingMessage='';drag=null;
  $('drawTool').value=drawingMode;renderDrawingControls();
}
function renderDrawingControls(){
  const count=savedDrawings().length;
  $('drawTool').disabled=!!replay;
  $('undoDrawing').hidden=!count||!!replay;$('clearLevels').hidden=!count||!!replay;
  const hint=replay?'Drawings hidden during stepped replay.':drawingMessage||(drawingMode==='level'?'Click a price to add a horizontal level. Esc to exit.':drawingMode==='trend'||drawingMode==='fib'?(drawingAnchor?'Click a different candle for the second anchor.':'Click the first anchor on the price chart.'):'');
  set('drawingHint',hint);$('drawingHint').hidden=!hint;
}
function addDrawing(d){
  const key=scopedDrawingKey(),list=savedDrawings(),clean=normalizeDrawing(d);
  if(!clean)return false;
  if(list.length>=MAX_DRAWINGS){drawingMessage='24 drawings on this chart. Undo or clear before adding more.';return false;}
  if(!list.length&&Object.keys(workspace.drawings).length>=MAX_DRAWING_KEYS){drawingMessage='32 chart scopes saved. Clear drawings on another chart before adding more.';return false;}
  workspace.drawings[key]=list.concat(clean);saveWorkspace();return true;
}
function removeDrawing(all=false){
  if(replay)return;
  const key=scopedDrawingKey(),list=savedDrawings();
  if(all||list.length<=1)delete workspace.drawings[key];else workspace.drawings[key]=list.slice(0,-1);
  drawingAnchor=null;drawingMessage='';saveWorkspace();draw();
}
$('drawTool').addEventListener('change',()=>{setDrawingMode($('drawTool').value);draw();});
$('undoDrawing').addEventListener('click',()=>removeDrawing());
$('clearLevels').addEventListener('click',()=>removeDrawing(true));
// Canvas chart: a bounded visible window, device-pixel-ratio scaling, and UI-only indicators.
const canvas=$('chart'), equityCanvas=$('equityChart'), oscCanvas=$('oscChart');
function canvasContext(c){
  const r=c.getBoundingClientRect();if(r.width<2||r.height<2)return null;
  const dpr=Math.min(window.devicePixelRatio||1,2), w=r.width,h=r.height;
  if(c.width!==Math.round(w*dpr)||c.height!==Math.round(h*dpr)){c.width=Math.round(w*dpr);c.height=Math.round(h*dpr);}
  const ctx=c.getContext('2d');ctx.setTransform(dpr,0,0,dpr,0,0);ctx.clearRect(0,0,w,h);return {ctx,w,h};
}
function sma(c,p){let sum=0;return c.map((x,i)=>{sum+=x.close;if(i>=p)sum-=c[i-p].close;return i+1>=p?sum/p:null;});}
function ema(c,p){let value=0;const k=2/(p+1);return c.map((x,i)=>{if(i<p)value+=x.close/p;else value=x.close*k+value*(1-k);return i+1>=p?value:null;});}
function bollinger(c,p=20,deviation=2){
  // Rolling centered moments avoid O(period * bars) work per redraw.
  let sum=0,squares=0;const base=c[0]?.close??0,upper=[],lower=[];
  for(let i=0;i<c.length;i++){
    const x=c[i].close-base;sum+=x;squares+=x*x;
    if(i>=p){const old=c[i-p].close-base;sum-=old;squares-=old*old;}
    if(i+1<p){upper.push(null);lower.push(null);continue;}
    const mean=sum/p,mid=base+mean,width=deviation*Math.sqrt(Math.max(0,squares/p-mean*mean));
    upper.push(mid+width);lower.push(mid-width);
  }
  return{upper,lower};
}
function vwap(c){let v=0,pv=0;return c.map(x=>{v+=x.volume;pv+=(x.high+x.low+x.close)/3*x.volume;return v>0?pv/v:null;});}
function rsi(c,p=14){let g=0,l=0;return c.map((x,i)=>{if(!i)return null;const d=x.close-c[i-1].close;if(i<=p){g+=Math.max(0,d)/p;l+=Math.max(0,-d)/p;}else{g=(g*(p-1)+Math.max(0,d))/p;l=(l*(p-1)+Math.max(0,-d))/p;}return i<p?null:g===0&&l===0?50:l===0?100:100-100/(1+g/l);});}
function macd(c,fastPeriod=12,slowPeriod=26,signalPeriod=9){
  const fast=ema(c,fastPeriod),slow=ema(c,slowPeriod);const main=c.map((_,i)=>fast[i]==null||slow[i]==null?null:fast[i]-slow[i]);
  let m=0,n=0;const k=2/(signalPeriod+1),signal=main.map(v=>{if(v==null)return null;n+=1;if(n<=signalPeriod)m+=v/signalPeriod;else m+=k*(v-m);return n>=signalPeriod?m:null;});
  return{main,signal};
}
function atr(c,p=14){
  let value=0;
  return c.map((x,i)=>{
    const prior=c[i-1]?.close,tr=i===0?x.high-x.low:Math.max(x.high-x.low,Math.abs(x.high-prior),Math.abs(x.low-prior));
    if(i<p)value+=tr/p;else value=(value*(p-1)+tr)/p;
    return i+1>=p?value:null;
  });
}
function drawOscillator(all,start,end){
  $('oscillator').hidden=!oscMode;if(!oscMode)return;
  const s=canvasContext(oscCanvas);if(!s)return;const {ctx,w,h}=s,left=14,right=w-88,top=10,bottom=h-10;
  if(right<=left||bottom<=top)return;
  const label=oscMode==='rsi'?'RSI '+periods.rsiPeriod:oscMode==='atr'?'ATR '+periods.atrPeriod:'MACD '+periods.macdFast+'/'+periods.macdSlow+'/'+periods.macdSignal;
  const series=oscMode==='rsi'?[rsi(all,periods.rsiPeriod).slice(start,end)]:oscMode==='atr'?[atr(all,periods.atrPeriod).slice(start,end)]:Object.values(macd(all,periods.macdFast,periods.macdSlow,periods.macdSignal)).map(x=>x.slice(start,end));
  const values=series.flat().filter(Number.isFinite);
  ctx.font='11px system-ui';ctx.textBaseline='middle';
  if(!values.length){ctx.fillStyle='#a6bbcf';ctx.fillText(label+' · awaiting warmup candles',left+3,top+4);return;}
  let lo=oscMode==='rsi'?0:oscMode==='atr'?Math.min(...values):Math.min(0,...values),hi=oscMode==='rsi'?100:Math.max(0,...values);if(hi===lo){const pad=Math.max(Math.abs(hi)*.01,1e-8);hi+=pad;lo-=pad;}
  const y=v=>top+(hi-v)/(hi-lo)*(bottom-top),x=i=>left+(i+.5)*(right-left)/Math.max(1,end-start);
  for(const v of oscMode==='rsi'?[30,70]:oscMode==='atr'?[lo,hi]:[...new Set([0,lo,hi])]){
    gridLine(ctx,left,y(v),right,y(v),'#2c3b50');ctx.fillStyle='#89a0b7';ctx.fillText(oscMode==='rsi'?fmt(v,0):priceFmt(v),right+6,y(v));
  }
  series.forEach((a,i)=>line(ctx,a,(v,j)=>[x(j),y(v)],i?'#f0b86a':'#bc9af0',1.5));
  ctx.fillStyle='#a6bbcf';ctx.fillText(label,left+3,top+4);
}
function line(ctx,data,positions,color,width=1.5){ctx.beginPath();ctx.strokeStyle=color;ctx.lineWidth=width;let started=false;data.forEach((v,i)=>{if(v==null||!Number.isFinite(v)){started=false;return;}const [x,y]=positions(v,i);if(started)ctx.lineTo(x,y);else{ctx.moveTo(x,y);started=true;}});ctx.stroke();}
function gridLine(ctx,x1,y1,x2,y2,color='#222939'){ctx.beginPath();ctx.strokeStyle=color;ctx.lineWidth=1;ctx.moveTo(x1,y1);ctx.lineTo(x2,y2);ctx.stroke();}
function chartAnchor(point){
  if(!axis||!point||point.x<axis.left||point.x>axis.right||point.y<axis.top||point.y>axis.bottom)return null;
  const index=Math.min(axis.times.length-1,Math.max(0,Math.floor((point.x-axis.left)/axis.step)));
  const price=axis.max-(point.y-axis.top)/(axis.bottom-axis.top)*(axis.max-axis.min);
  const anchor={time:axis.times[index],price};
  return validAnchor(anchor)?anchor:null;
}
function addAtChartPoint(point){
  if(replay||drawingMode==='pan')return false;
  const anchor=chartAnchor(point);
  if(!anchor)return false;
  drawingMessage='';
  if(drawingMode==='level')return addDrawing({kind:'level',price:anchor.price});
  if(!drawingAnchor){drawingAnchor=anchor;return true;}
  if(drawingAnchor.time===anchor.time){drawingMessage='Choose a different candle for the second anchor.';return false;}
  const ok=addDrawing({kind:drawingMode,a:drawingAnchor,b:anchor});
  drawingAnchor=null;return ok;
}
function renderChartDrawings(ctx,geometry,pointer){
  if(replay)return;
  const {left,right,top,bottom,min,max,times,step}=geometry;
  const dt=times.length>1?times[1]-times[0]:({'1m':60000,'5m':300000,'15m':900000,'1h':3600000,'4h':14400000,'1d':86400000}[selected.interval]||60000);
  if(!(dt>0))return;
  const first=times[0]-dt/2,last=times.at(-1)+dt/2,xx=t=>left+(t-first)/dt*step,yy=v=>top+(max-v)/(max-min)*(bottom-top);
  const horizontal=(from,to,price,color,label)=>{
    if(price<min||price>max||!Number.isFinite(price))return;
    gridLine(ctx,from,yy(price),to,yy(price),color);
    if(label){ctx.fillStyle=color;ctx.font='10px system-ui';ctx.fillText(label,Math.min(Math.max(left+3,from+3),right-70),Math.min(bottom-5,Math.max(top+5,yy(price)-7)));ctx.font='11px system-ui';}
  };
  ctx.save();ctx.beginPath();ctx.rect(left,top,right-left,bottom-top);ctx.clip();
  const drawOne=(d,preview=false)=>{
    const color=preview?'#8b97ae':'#d8a4f0';ctx.setLineDash(preview?[3,4]:[5,4]);
    if(d.kind==='level'){horizontal(left,right,d.price,color,priceFmt(d.price));return;}
    const t0=Math.max(first,Math.min(d.a.time,d.b.time)),t1=Math.min(last,Math.max(d.a.time,d.b.time));
    if(t0>t1||d.a.time===d.b.time)return;
    if(d.kind==='trend'){
      const price=t=>d.a.price+(d.b.price-d.a.price)*(t-d.a.time)/(d.b.time-d.a.time);
      const y0=yy(price(t0)),y1=yy(price(t1));
      if(Number.isFinite(y0)&&Number.isFinite(y1))gridLine(ctx,xx(t0),y0,xx(t1),y1,color);
    }else{
      for(const ratio of [0,.236,.382,.5,.618,.786,1]){
        const price=d.a.price+(d.b.price-d.a.price)*ratio;
        horizontal(xx(t0),xx(t1),price,color,raw(ratio*100,1)+'%');
      }
    }
    ctx.setLineDash([]);
  };
  for(const d of savedDrawings())drawOne(d);
  if(drawingAnchor){
    const anchorX=xx(drawingAnchor.time),anchorY=yy(drawingAnchor.price);
    if(Number.isFinite(anchorX)&&Number.isFinite(anchorY)){ctx.setLineDash([]);ctx.fillStyle='#f0d4ff';ctx.fillRect(anchorX-3,anchorY-3,6,6);}
    const b=chartAnchor(pointer);if(b&&b.time!==drawingAnchor.time)drawOne({kind:drawingMode,a:drawingAnchor,b},true);
  }
  ctx.restore();
}
function draw(){
  if(page!=='market')return;
  renderDrawingControls();
  const surface=canvasContext(canvas);if(!surface){axis=null;return;}const{ctx,w,h}=surface,all=archiveMode?(archivePage?.bars||[]):replay?replay.candles.slice(0,replay.index):(state?.market.candles||[]);
  $('chartEmpty').hidden=all.length>0;if(!all.length){axis=null;$('oscillator').hidden=true;canvasContext(oscCanvas);return;}
  visibleCount=Math.max(12,Math.min(1000,visibleCount));offset=Math.max(0,Math.min(Math.max(0,all.length-12),offset));
  const end=Math.max(1,all.length-offset),start=Math.max(0,end-visibleCount),candles=all.slice(start,end);
  if(!candles.length)return;
  const left=14,right=w-88,top=13,bottom=h-28,volH=showVolume?Math.min(75,(bottom-top)*.23):0,priceBottom=bottom-volH-(showVolume?8:0);
  if(right-left<40||priceBottom<=top){axis=null;return;}
  const smaValues=showSma?sma(all,periods.smaPeriod).slice(start,end):[],emaValues=showEma?ema(all,periods.emaPeriod).slice(start,end):[];
  const bb=showBoll?bollinger(all,periods.bollPeriod,periods.bollDeviation):null,bbu=bb?bb.upper.slice(start,end):[],bbl=bb?bb.lower.slice(start,end):[],vw=showVwap?vwap(all).slice(start,end):[];
  const overlay=smaValues.concat(emaValues,bbu,bbl,vw).filter(v=>v!=null);
  const lows=candles.map(c=>c.low).concat(overlay),highs=candles.map(c=>c.high).concat(overlay);

  let min=Math.min(...lows),max=Math.max(...highs);const pad=Math.max((max-min)*.08,max*.00005,1e-8);min-=pad;max+=pad;
  const y=v=>top+(max-v)/(max-min)*(priceBottom-top);
  const step=(right-left)/candles.length,x=i=>left+(i+.5)*step;
  axis={top,bottom:priceBottom,left,right,min,max,step,times:candles.map(c=>c.time)};
  ctx.font='11px system-ui';ctx.textBaseline='middle';
  for(let i=0;i<=5;i++){const v=max-(max-min)*i/5,yy=y(v);gridLine(ctx,left,yy,right,yy);ctx.fillStyle='#8394aa';ctx.fillText(priceFmt(v),right+7,yy);}
  const marks=Math.max(2,Math.floor((right-left)/95));
  for(let i=0;i<marks;i++){const idx=Math.min(candles.length-1,Math.round(i*(candles.length-1)/(marks-1)));const xx=x(idx);gridLine(ctx,xx,top,xx,bottom,'#1b2230');const date=new Date(candles[idx].time);ctx.fillStyle='#8394aa';ctx.textAlign='center';ctx.fillText(['1d','4h','1h'].includes(selected.interval)&&candles.length>60?date.toISOString().slice(5,10):date.toISOString().slice(11,16),Math.min(right-15,Math.max(left+15,xx)),bottom+15);ctx.textAlign='left';}
  const volumes=candles.map(c=>c.volume);const volMax=Math.max(1,...volumes);
  if(showVolume){gridLine(ctx,left,priceBottom+4,right,priceBottom+4);candles.forEach((c,i)=>{ctx.fillStyle=c.close>=c.open?'#226a63':'#653947';const bh=c.volume/volMax*volH;ctx.fillRect(x(i)-Math.max(1,step*.65)/2,bottom-bh,Math.max(1,step*.65),bh);});}
  if(chartMode==='candles'){candles.forEach((c,i)=>{const color=c.close>=c.open?'#30d5ac':'#ff7189',xx=x(i),bw=Math.max(1,Math.min(14,step*.65));gridLine(ctx,xx,y(c.high),xx,y(c.low),color);ctx.fillStyle=color;ctx.fillRect(xx-bw/2,Math.min(y(c.open),y(c.close)),bw,Math.max(1,Math.abs(y(c.open)-y(c.close))));});}
  else line(ctx,candles.map(c=>c.close),(v,i)=>[x(i),y(v)],'#77b9ff',2);
  if(showSma)line(ctx,smaValues,(v,i)=>[x(i),y(v)],'#a698ff');
  if(showEma)line(ctx,emaValues,(v,i)=>[x(i),y(v)],'#f0b86a');
  if(showBoll){line(ctx,bbu,(v,i)=>[x(i),y(v)],'#a08de8');line(ctx,bbl,(v,i)=>[x(i),y(v)],'#a08de8');}
  if(showVwap)line(ctx,vw,(v,i)=>[x(i),y(v)],'#3cdbcb');
  renderChartDrawings(ctx,axis,pointer);
  if(!replay&&!archiveMode){
    const dt=candles.length>1?candles[1].time-candles[0].time:60000;
    for(const f of state?.account.fills||[]){if(f.symbol!==selected.symbol||f.time<candles[0].time||f.time>=candles.at(-1).time+dt)continue;
      const i=candles.findIndex(c=>f.time>=c.time&&f.time<c.time+dt),p=Number(f.price);
      if(i>=0&&p>=min&&p<=max){ctx.fillStyle=f.side==='buy'?'#30d5ac':'#ff7189';ctx.fillRect(x(i)-4,y(p)-4,8,8);ctx.fillStyle='#08131d';ctx.font='8px system-ui';ctx.fillText(f.side==='buy'?'B':'S',x(i)-3,y(p));ctx.font='11px system-ui';}
    }
  }
  set('legend',[showSma?'SMA '+periods.smaPeriod+(smaValues.at(-1)!=null?'  '+priceFmt(smaValues.at(-1)):''):'',showEma?'EMA '+periods.emaPeriod:'',showBoll?'Bollinger '+periods.bollPeriod+'/'+raw(periods.bollDeviation,1):'',showVwap?'VWAP (loaded bars)':''].filter(Boolean).join(' · ')||'Price');
  drawOscillator(all,start,end);
  const last=candles.at(-1);ctx.setLineDash([4,4]);gridLine(ctx,left,y(last.close),right,y(last.close),'#6684a7');ctx.setLineDash([]);
  ctx.fillStyle=last.close>=last.open?'#126754':'#97364c';ctx.fillRect(right+1,y(last.close)-9,w-right-1,18);ctx.fillStyle='#f0f6fc';ctx.fillText(priceFmt(last.close),right+5,y(last.close));
  let chosen=last;
  if(pointer&&pointer.x>=left&&pointer.x<=right&&pointer.y>=top&&pointer.y<=bottom){const i=Math.max(0,Math.min(candles.length-1,Math.floor((pointer.x-left)/step)));chosen=candles[i];ctx.setLineDash([3,3]);gridLine(ctx,x(i),top,x(i),bottom,'#7891ad');gridLine(ctx,left,pointer.y,right,pointer.y,'#7891ad');ctx.setLineDash([]);const t=new Date(chosen.time).toISOString().slice(5,16).replace('T',' ');const tx=Math.min(right-80,Math.max(left,x(i)-40));ctx.fillStyle='#29415b';ctx.fillRect(tx,bottom+5,80,19);ctx.fillStyle='#e6edf5';ctx.fillText(t,tx+5,bottom+14);}
  set('chartReadout','O '+priceFmt(chosen.open)+'   H '+priceFmt(chosen.high)+'   L '+priceFmt(chosen.low)+'   C '+priceFmt(chosen.close)+'   Vol '+raw(chosen.volume,2));
}
function drawPerformance(){
  if(page!=='performance')return;
  const s=canvasContext($('performanceCanvas')),data=performanceData?.source===selected.source&&performanceData.range===performanceRange?performanceData.points:[];
  if(!s||!data.length)return;
  const{ctx,w,h}=s,left=14,right=w-83,top=18,bottom=h-29;
  if(right<=left||bottom<=top)return;
  const vals=data.map(p=>Number(p.equity));let lo=Math.min(...vals),hi=Math.max(...vals);
  const pad=Math.max((hi-lo)*.1,hi*.0001,.01);lo-=pad;hi+=pad;
  const start=data[0].time,end=data.at(-1).time,span=end-start;
  const x=p=>span?left+(p.time-start)/span*(right-left):(left+right)/2,y=v=>top+(hi-v)/(hi-lo)*(bottom-top);
  ctx.font='11px system-ui';ctx.textBaseline='middle';
  for(let i=0;i<=4;i++){const v=hi-(hi-lo)*i/4;gridLine(ctx,left,y(v),right,y(v));ctx.fillStyle='#8394aa';ctx.fillText(fmt(v,2),right+5,y(v));}
  const full=p=>p.live_positions===p.positions;
  for(let i=1;i<data.length;i++){
    const a=data[i-1],b=data[i];
    if(full(a)&&full(b)&&!b.gap_before){
      ctx.beginPath();ctx.strokeStyle='#a698ff';ctx.lineWidth=2;ctx.moveTo(x(a),y(vals[i-1]));ctx.lineTo(x(b),y(vals[i]));ctx.stroke();
    }
  }
  data.forEach((p,i)=>{if(!full(p)||i===0||p.gap_before||i===data.length-1){
    ctx.fillStyle=full(p)?'#a698ff':'#f0b86a';ctx.fillRect(x(p)-2,y(vals[i])-2,4,4);
  }});
  ctx.fillStyle='#8394aa';ctx.textAlign='center';
  const labels=Math.max(2,Math.min(6,Math.floor((right-left)/95)));
  for(let i=0;i<labels;i++){const t=start+span*i/(labels-1),date=new Date(t),xx=span?left+i*(right-left)/(labels-1):(left+right)/2;
    ctx.fillText(span>86_400_000?date.toISOString().slice(5,16).replace('T',' '):date.toISOString().slice(11,16),Math.max(left+20,Math.min(right-20,xx)),bottom+15);if(!span)break;}
  ctx.textAlign='left';
  if(performancePointer!=null){
    const target=start+Math.max(0,Math.min(1,(performancePointer-left)/(right-left)))*span;
    const p=data.reduce((best,v)=>Math.abs(v.time-target)<Math.abs(best.time-target)?v:best,data[0]);
    ctx.setLineDash([3,3]);gridLine(ctx,x(p),top,x(p),bottom,'#70859d');ctx.setLineDash([]);
    ctx.fillStyle=full(p)?'#d3cbff':'#f0b86a';ctx.fillRect(x(p)-3,y(Number(p.equity))-3,6,6);
    set('performanceReadout',timeUtc(p.time)+' · '+fmt(p.equity)+' USDT · '+(full(p)?'Fully marked':'Incomplete marks'));
  }
}
$('performanceCanvas').addEventListener('pointermove',e=>{performancePointer=e.offsetX;drawPerformance();});
$('performanceCanvas').addEventListener('pointerleave',()=>{performancePointer=null;renderPerformanceHistory();});
function drawResearch(){
  if(!report){$('researchMetrics').innerHTML='<div class="empty">Run a backtest to view results.</div>';$('researchFills').innerHTML='';set('researchFillSummary','');$('optimizerPanel').hidden=true;canvasContext(equityCanvas);return;}
  const r=report;
  const metric=(name,val,type='')=>'<div><span>'+name+'</span><strong class="'+type+'">'+val+'</strong></div>';
  $('researchMetrics').innerHTML=metric('Ending equity',fmt(r.final_equity)+' USDT')+metric('Net return',fmt(r.net_return_pct)+'%',r.net_return_pct>=0?'positive':'negative')+metric('Buy & hold',fmt(r.benchmark_pct)+'%')+metric('Max drawdown',fmt(r.max_drawdown_pct)+'%','negative')+metric('Completed trades',r.completed_trades)+metric('Win rate',fmt(r.win_rate_pct)+'%')+metric('Total executions',r.trades)+metric('Simulated fees',fmt(r.fees)+' USDT');
  const executionCount=(r.fills||[]).length;
  set('researchFillSummary',executionCount>300?'Showing latest 300 of '+executionCount.toLocaleString('en-US')+' executions · CSV includes all.':'');
  $('researchFills').innerHTML=table(['UTC','Side','Price','Size','Fee','P&L'],(r.fills||[]).slice(-300).reverse().map(f=>[new Date(f.time).toISOString().slice(0,16).replace('T',' '),esc(f.side),priceFmt(f.price),raw(f.quantity,8),fmt(f.fee),fmt(f.pnl)]));
  $('optimizerPanel').hidden=!optimized;
  if(optimized){$('optimizerResults').innerHTML='<p class="caption">Selected '+optimized.selected.fast+' / '+optimized.selected.slow+' on '+optimized.train_bars+' training bars. Equity chart shows unseen holdout only.</p>'+table(['First','Second','Train return','Train drawdown'],optimized.trials.map(t=>[t.fast,t.slow,fmt(t.train_return_pct)+'%',fmt(t.train_drawdown_pct)+'%']));}
  const s=canvasContext(equityCanvas);if(!s||!r.curve.length)return;
  const{ctx,w,h}=s,series=r.curve,stride=Math.max(1,Math.ceil(series.length/1500)),data=series.filter((_,i)=>i%stride===0||i===series.length-1),left=15,right=w-80,top=16,bottom=h-28;
  let lo=Infinity,hi=-Infinity;for(const p of series){lo=Math.min(lo,p.equity,p.benchmark);hi=Math.max(hi,p.equity,p.benchmark);}const pad=Math.max((hi-lo)*.12,1);lo-=pad;hi+=pad;
  const x=i=>left+i/Math.max(1,data.length-1)*(right-left),y=v=>top+(hi-v)/(hi-lo)*(bottom-top);
  ctx.font='11px system-ui';ctx.textBaseline='middle';for(let i=0;i<=5;i++){const v=hi-(hi-lo)*i/5;gridLine(ctx,left,y(v),right,y(v));ctx.fillStyle='#8394aa';ctx.fillText(fmt(v,0),right+6,y(v));}
  line(ctx,data.map(p=>p.benchmark),(v,i)=>[x(i),y(v)],'#f0b86a',1.7);line(ctx,data.map(p=>p.equity),(v,i)=>[x(i),y(v)],'#a698ff',2);
  ctx.fillStyle='#8394aa';for(let i=0;i<4;i++){const j=Math.round((data.length-1)*i/3);ctx.fillText(new Date(data[j].time).toISOString().slice(5,10),Math.min(right-33,x(j)),bottom+15);}
}
canvas.addEventListener('wheel',e=>{
  e.preventDefault();visibleCount=Math.max(12,Math.min(1000,Math.round(visibleCount*(e.deltaY>0?1.14:.87))));draw();
  if(!zoomSavePending){zoomSavePending=true;setTimeout(()=>{zoomSavePending=false;persistView();},300);}
},{passive:false});
canvas.addEventListener('pointerdown',e=>{
  if(drawingMode!=='pan'){addAtChartPoint({x:e.offsetX,y:e.offsetY});draw();return;}
  canvas.setPointerCapture(e.pointerId);drag={start:e.offsetX,offset};pointer={x:e.offsetX,y:e.offsetY};draw();
});
canvas.addEventListener('pointermove',e=>{pointer={x:e.offsetX,y:e.offsetY};if(drag)offset=drag.offset+Math.round((e.offsetX-drag.start)/Math.max(2,axis?.step??(canvas.clientWidth-90)/visibleCount));draw();});
canvas.addEventListener('pointerup',()=>{drag=null;draw();});canvas.addEventListener('pointercancel',()=>{drag=null;pointer=null;draw();});canvas.addEventListener('pointerleave',()=>{if(!drag){pointer=null;draw();}});
$('resetView').addEventListener('click',()=>{offset=0;visibleCount=110;pointer=null;persistView();draw();});
$('chartType').addEventListener('click',()=>{chartMode=chartMode==='candles'?'line':'candles';refreshStudyControls();persistView();draw();});
for(const [id,fn] of [['smaToggle',()=>showSma=!showSma],['emaToggle',()=>showEma=!showEma],['volumeToggle',()=>showVolume=!showVolume],['bollToggle',()=>showBoll=!showBoll],['vwapToggle',()=>showVwap=!showVwap]])$(id).addEventListener('click',()=>{fn();refreshStudyControls();persistView();draw();});
for(const [id,mode] of [['rsiToggle','rsi'],['macdToggle','macd'],['atrToggle','atr']])$(id).addEventListener('click',()=>{
  oscMode=oscMode===mode?'':mode;refreshStudyControls();persistView();draw();
});
new ResizeObserver(()=>drawPerformance()).observe($('performanceCanvas').parentElement);
new ResizeObserver(()=>draw()).observe($('chartArea'));new ResizeObserver(()=>{if(page==='research')drawResearch();}).observe(equityCanvas.parentElement);
applyView(workspace.current);setDrawingMode('pan');renderWorkspaceWarning();renderControls();actionAvailability();poll();
