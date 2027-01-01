"""Browser UI contract smoke test using a deliberately mocked local engine.

Run with Python 3 + playwright installed and Chromium available.
This validates UI behavior, not Rust or Binance connectivity.
"""
from decimal import Decimal
import json
import math
import os
import threading
import time
from pathlib import Path
from urllib.parse import urlsplit, parse_qs
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from playwright.sync_api import sync_playwright

WEB = Path(__file__).resolve().parents[1] / "web"
selection = {"source": "binance", "symbol": "BTCUSDT", "interval": "5m"}
generation = 1
fills = []
orders = []
positions = {}
cash = 10000
fresh = True
automation = {"running":False}
history_job = {"phase":"idle","automatic":False,"pages":0,"received":0,"message":"Download older public candles on demand."}


def snapshot():
    px = {"BTCUSDT": 96500, "ETHUSDT": 3150, "SOLUSDT": 145, "BNBUSDT": 610, "XRPUSDT": 1.25}[selection["symbol"]]
    now = int(time.time() * 1000)
    candles = []
    last = px * .97
    for i in range(300):
        close = px * (.97 + i * .00012 + .008 * math.sin(i / 12) + .003 * math.sin(i * 2.1))
        candles.append(dict(time=now - (299-i)*300000,open=last,close=close,high=max(last,close)*1.001,low=min(last,close)*.999,volume=4+8*abs(math.sin(i)),closed=i<299))
        last=close
    px = candles[-1]["close"]
    book = {k:[{"price":str(px*(1+s*.00008*i)), "quantity":str(i*0.05+0.2)} for i in range(1,21)] for k,s in [("bids",-1),("asks",1)]}
    return {"market":{"selection":selection,"generation":generation,"candles":candles,"instrument":{"price_tick":"0.01","quantity_step":"0.00001","min_notional":"5","max_quantity":"10","max_notional":None,"limit":{"quantity_step":"0.00001","min_notional":"5","max_quantity":"100","max_notional":None,"price_tick":"0.01"}},"research_bars":299,"history_total":2000,"history_job":history_job,"book":book,"trades":[{"time":now-1000*i,"price":str(px*(1+i*.00003)),"quantity":"0.12","sell":i%2==0} for i in range(15)],"status":"ready","detail":"Mocked market for UI acceptance","local_us":44,"last_update_ms":now},
            "automation":automation,"fresh":fresh,"book_age_ms":40,"account":{"cash":str(cash),"equity":str(cash+sum(float(p["quantity"])*float(p["mark"]) for p in positions.values())),"realized":"0","fees":"0.1","positions":positions,"fills":fills,"open_orders":orders,"available_cash":str(cash-sum(float(o["remaining"])*float(o["price"])*1.001 for o in orders if o["side"]=="buy"))},"initial_cash":10000,"fee_bps":10,"max_order_notional":2500,"symbols":[],"intervals":[]}


class Handler(SimpleHTTPRequestHandler):
    def __init__(self,*a,**kw):super().__init__(*a,directory=str(WEB),**kw)
    def log_message(self,*args):pass
    def respond(self,obj,code=200):
        encoded=json.dumps(obj).encode()
        self.send_response(code);self.send_header("Content-Type","application/json");self.send_header("Content-Length",str(len(encoded)));self.end_headers();self.wfile.write(encoded)
    def do_GET(self):
        if self.path=="/api/state":return self.respond(snapshot())
        if self.path.startswith("/api/history/page?"):
            q=parse_qs(urlsplit(self.path).query)
            assert int(q["generation"][0])==generation
            bars=[c for c in snapshot()["market"]["candles"] if c["closed"]]
            older="before" in q
            if older:
                before=int(q["before"][0])
                bars=[dict(c,time=before-(100-i)*300000-600000) for i,c in enumerate(bars[:100])]
            else:
                bars=bars[-100:]
            return self.respond(dict(generation=generation,selection=selection,bars=bars,has_older=not older,has_newer=older,gap_before=not older,gap_after=older))
        if self.path.startswith("/api/portfolio?"):
            q=parse_qs(urlsplit(self.path).query)
            source=q["source"][0];range_=q["range"][0]
            now=int(time.time()*1000)
            points=[dict(time=now-25000,equity="10000",cash="9000",fees="1",realized="0",positions=1,live_positions=1,interval_ms=10000,gap_before=True),
                    dict(time=now-15000,equity="10020",cash="9000",fees="1",realized="0",positions=1,live_positions=1,interval_ms=10000,gap_before=False),
                    dict(time=now-5000,equity="10010",cash="9000",fees="1",realized="0",positions=1,live_positions=0,interval_ms=10000,gap_before=True)] if source=="binance" else []
            return self.respond(dict(source=source,range=range_,initial_cash="10000",points=points,samples=len(points),complete_samples=2 if points else 0,
                latest=points[-1] if points else None,period_return_pct="0.2" if points else None,max_drawdown_pct="0" if points else None,
                first_complete_ms=points[0]["time"] if points else None,last_complete_ms=points[1]["time"] if points else None,
                saved_at=points[0]["time"] if points else None,error=None))
        if self.path=="/api/screener":
            return self.respond({"updated_ms":int(time.time()*1000),"rows":[
                dict(symbol=s,lastPrice=str(p),highPrice=str(p*1.02),lowPrice=str(p*.99),priceChangePercent=str(i-2),quoteVolume=str(1e6/(i+1)))
                for i,(s,p) in enumerate(zip(["BTCUSDT","ETHUSDT","SOLUSDT","BNBUSDT","XRPUSDT"],[96500,3150,145,610,1.25]))]})
        return super().do_GET()
    def do_POST(self):
        global selection,generation,cash
        assert self.headers["X-Terminal-Request"]=="1"
        body=json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path=="/api/select":
            selection=body;generation+=1
            return self.respond({"generation":generation})
        if self.path=="/api/history/start":
            assert body["generation"]==generation and body["target"]==25000
            history_job.update(phase="running",message="Downloading fixture history")
            return self.respond(history_job)
        if self.path=="/api/history/cancel":
            assert body["generation"]==generation
            history_job.update(phase="cancelled",message="Cancelled; completed pages remain cached")
            return self.respond(history_job)
        if self.path=="/api/paper/max":
            return self.respond({"quantity":str((Decimal("0.04" if body["side"]=="buy" else "0.01") * Decimal(body.get("percent", 100))/100).normalize())})
        if self.path=="/api/paper/limit":
            assert body["generation"]==generation
            order=dict(id=77,time=int(time.time()*1000),symbol=selection["symbol"],side=body["side"],quantity=body["quantity"],remaining=body["quantity"],price=body["price"])
            orders.append(order)
            return self.respond(order)
        if self.path=="/api/paper/protection":
            assert body["generation"]==generation and body["side"]=="sell"
            assert body["kind"] in ("stop_loss","trailing_stop")
            p={"kind":body["kind"],"triggered":False}
            trigger=body["value"]
            if body["kind"]=="trailing_stop":
                p.update(percent=body["value"],peak="100000")
                trigger=str(Decimal(p["peak"])*(1-Decimal(p["percent"])/100))
            order=dict(id=78,time=int(time.time()*1000),symbol=selection["symbol"],side="sell",quantity=body["quantity"],remaining=body["quantity"],price=trigger,protection=p)
            orders.append(order)
            return self.respond(order)
        if self.path=="/api/paper/cancel":
            assert body["generation"]==generation
            order=next(o for o in orders if o["id"]==body["id"])
            orders.remove(order)
            return self.respond(order)
        if self.path=="/api/automation/start":
            automation.update(running=True,market=selection["symbol"],rules=body,message="Waiting",loss_limit=body["loss_limit"])
            return self.respond(automation)
        if self.path=="/api/automation/stop":
            automation.update(running=False,message="Stopped")
            return self.respond(automation)
        if self.path=="/api/paper/orders":
            assert body["generation"]==generation
            q=float(body["quantity"])
            if q>1:return self.respond({"error":"Insufficient visible liquidity"},400)
            p=float(snapshot()["market"]["book"]["asks"][0]["price"])
            fill={"id":1,"time":int(time.time()*1000),"symbol":selection["symbol"],"side":body["side"],"quantity":str(q),"price":str(p),"notional":str(q*p),"fee":"0.1","realized":"0"}
            fills.insert(0,fill);cash-=q*p
            positions[selection["symbol"]]={"quantity":str(q),"cost":str(q*p),"mark":str(p),"mark_time":int(time.time()*1000)}
            return self.respond(fill)
        if self.path=="/api/backtest":
            assert body["generation"]==generation
            if body["fast"]>=body["slow"]:return self.respond({"error":"Invalid periods"},400)
            return self.respond({"bars":100,"final_equity":10234,"net_return_pct":2.34,"benchmark_pct":1.1,"max_drawdown_pct":2,"fees":12,"trades":2,"completed_trades":1,"win_rate_pct":100,"curve":[{"time":1000*i,"equity":10000+2.34*i,"benchmark":10000+1.1*i} for i in range(100)]})
        return self.respond({"error":"Unknown route"},404)


def main():
    global fresh
    server=ThreadingHTTPServer(("127.0.0.1",0),Handler)
    threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        with sync_playwright() as p:
            executable=os.environ.get("CHROMIUM_PATH") or ("/usr/bin/chromium" if Path("/usr/bin/chromium").exists() else None)
            browser=p.chromium.launch(executable_path=executable,args=["--no-sandbox"])
            page=browser.new_page(viewport={"width":1440,"height":1000},device_scale_factor=1)
            errors=[]
            page.on("pageerror",lambda e:errors.append(str(e)))
            page.goto(f"http://127.0.0.1:{server.server_address[1]}")
            page.wait_for_function("document.getElementById('status').textContent.includes('connected')")
            assert page.locator("#source").input_value()=="binance"
            assert page.locator("#submitOrder").is_enabled()
            assert page.locator("#quantityStep").inner_text()=="0.00001"
            assert "5–" in page.locator("#orderLimit").inner_text()
            assert page.locator("#chart").evaluate("c=>c.width>300 && c.height>200")
            if os.environ.get("TERMINAL_SCREENSHOT"):page.screenshot(path=os.environ["TERMINAL_SCREENSHOT"],full_page=True)
            for width,height in [(1920,1080),(1366,768),(1280,720),(1024,768),(810,900),(390,844)]:
                page.set_viewport_size({"width":width,"height":height})
                assert page.evaluate("document.documentElement.scrollWidth<=window.innerWidth"),width
                assert page.locator("#chart").bounding_box()["height"]>195,width
                assert page.locator("#orderAsset").evaluate("x=>x.offsetHeight<=parseFloat(getComputedStyle(x).lineHeight)+1 && x.scrollWidth<=x.clientWidth"),width
                if width>=1024:
                    box=page.locator("#submitOrder").bounding_box()
                    assert box["y"]+box["height"]<=height,(width,box)
                for panel in ["#orderPanel","#bookPanel","#chartPanel"]:
                    assert page.locator(panel).evaluate("x=>x.scrollWidth<=x.clientWidth+1 && x.scrollHeight<=x.clientHeight+1"),(width,panel)
                if os.environ.get("TERMINAL_SCREENSHOT") and width in (1366,390):
                    page.screenshot(path=f"layout-{width}.png",full_page=True)
            page.set_viewport_size({"width":1366,"height":768})
            # Customize indicators and save an independent named chart layout.
            page.locator("#studyMenu summary").click()
            page.locator("#openChartSettings").click()
            assert page.locator("#chartSettings").is_visible()
            page.locator("#smaPeriod").fill("33")
            page.locator("#atrPeriod").fill("21")
            page.locator("#macdFast").fill("30")
            page.locator("#applyStudies").click()
            assert "less than slow" in page.locator("#indicatorStatus").inner_text()
            page.locator("#macdFast").fill("8")
            page.locator("#applyStudies").click()
            assert "Settings saved" in page.locator("#indicatorStatus").inner_text()
            page.locator("#layoutName").fill("Trend 33")
            page.locator("#saveLayout").click()
            assert "Saved Trend 33" in page.locator("#layoutStatus").inner_text()
            page.locator("#resetStudies").click()
            assert page.locator("#smaPeriod").input_value()=="20"
            page.locator("#loadLayout").click()
            assert page.locator("#smaPeriod").input_value()=="33"
            for width,height in [(1366,768),(810,900),(390,844)]:
                page.set_viewport_size({"width":width,"height":height})
                assert page.locator("#chartSettings").evaluate("x=>x.scrollWidth<=x.clientWidth+1"),(width,"settings")
                assert page.evaluate("document.documentElement.scrollWidth<=window.innerWidth"),(width,"settings")
            page.set_viewport_size({"width":1366,"height":768})
            page.locator("#closeChartSettings").click()
            page.locator("#studyMenu summary").click()
            assert page.locator("#smaToggle").inner_text()=="SMA 33"
            page.locator("#atrToggle").click()
            assert page.locator("#oscillator").is_visible()
            page.locator("#studyMenu summary").click()
            page.locator("#watchPin").click()
            assert page.locator("#watchPin").inner_text()=="Pin"
            assert "temporary" in page.locator("#watchStatus").inner_text()
            # Two-point drawings use chart coordinates, never account or order state.
            page.locator("#drawTool").select_option("trend")
            page.locator("#chart").click(position={"x":70,"y":45})
            assert "second anchor" in page.locator("#drawingHint").inner_text()
            page.locator("#chart").click(position={"x":160,"y":75})
            assert page.locator("#undoDrawing").is_visible()
            page.locator("#drawTool").select_option("fib")
            page.locator("#chart").click(position={"x":85,"y":48})
            page.locator("#chart").click(position={"x":180,"y":80})
            page.locator("#drawTool").select_option("level")
            page.locator("#chart").click(position={"x":125,"y":70})
            assert page.locator("#chart").evaluate("()=>JSON.parse(localStorage.getItem('trading-terminal.workspace.v1')).drawings['binance:BTCUSDT:5m'].length===3")
            page.locator("#drawTool").select_option("pan")
            assert page.locator("#submitOrder").is_enabled()
            page.locator('[data-interval="15m"]').click()
            page.wait_for_function("document.querySelector('#chartLabel').textContent.includes('15m') && !document.querySelector('#submitOrder').disabled")
            assert not page.locator("#undoDrawing").is_visible()
            page.locator('[data-interval="5m"]').click()
            page.wait_for_function("document.querySelector('#chartLabel').textContent.includes('5m') && !document.querySelector('#submitOrder').disabled")
            assert page.locator("#undoDrawing").is_visible()
            page.reload()
            page.wait_for_function("document.getElementById('status').textContent.includes('connected')")
            assert page.locator("#watchPin").inner_text()=="Pin"
            assert page.locator("#atrToggle").get_attribute("aria-pressed")=="true"
            assert page.locator("#undoDrawing").is_visible()
            assert page.locator("#chart").evaluate("()=>JSON.parse(localStorage.getItem('trading-terminal.workspace.v1')).layouts[0].name==='Trend 33'")
            page.locator("#replayToggle").click()
            assert page.locator("#drawTool").is_disabled()
            assert not page.locator("#undoDrawing").is_visible()
            page.locator("#replayToggle").click()
            assert page.locator("#undoDrawing").is_visible()
            page.locator("#undoDrawing").click()
            assert page.locator("#chart").evaluate("()=>JSON.parse(localStorage.getItem('trading-terminal.workspace.v1')).drawings['binance:BTCUSDT:5m'].length===2")
            page.locator("#clearLevels").click()
            assert not page.locator("#undoDrawing").is_visible()
            page.locator("#watchPin").click()
            page.locator("#studyMenu summary").click()
            page.locator("#openChartSettings").click()
            page.locator("#resetStudies").click()
            page.locator("#deleteLayout").click()
            page.locator("#closeChartSettings").click()
            page.locator("#orderType").select_option("limit")
            assert page.locator("#submitOrder").is_disabled()
            page.locator("#limitPrice").fill("90000")
            assert page.locator("#limitPrice").evaluate("x=>x.checkValidity()")
            assert page.locator("#submitOrder").is_enabled()
            for width,height in [(1366,768),(1280,720),(390,844)]:
                page.set_viewport_size({"width":width,"height":height})
                assert page.locator("#orderPanel").evaluate("x=>x.scrollWidth<=x.clientWidth+1 && x.scrollHeight<=x.clientHeight+1"),(width,"limit")
                assert page.evaluate("document.documentElement.scrollWidth<=window.innerWidth"),width
            page.set_viewport_size({"width":1366,"height":768})
            page.locator("#quantity").fill("0.01")
            page.locator("#submitOrder").click()
            page.locator("#openOrders [data-cancel-id='77']").wait_for()
            assert page.locator("#orderCount").inner_text()=="1"
            assert page.locator("#startAuto").is_disabled()
            page.locator("#openOrders [data-cancel-id='77']").click()
            page.wait_for_function("document.querySelector('#orderCount').textContent==='0'")
            positions["BTCUSDT"]={"quantity":"0.02","cost":"1900","mark":"97000","mark_time":int(time.time()*1000)}
            for kind,value,expected in [("stop_loss","90000","Stop loss"),("trailing_stop","2.5","Trailing 2.5%")]:
                page.locator("#orderType").select_option(kind)
                assert page.locator("#buySide").is_disabled()
                assert page.locator("#sellSide").get_attribute("aria-pressed")=="true"
                assert page.locator("#submitOrder").is_disabled()
                page.locator("#limitPrice").fill(value)
                assert page.locator("#limitPrice").evaluate("x=>x.checkValidity()")
                assert page.locator("#submitOrder").is_enabled()
                for width,height in [(1366,768),(1280,720),(390,844)]:
                    page.set_viewport_size({"width":width,"height":height})
                    assert page.evaluate("document.documentElement.scrollWidth<=window.innerWidth"),(width,kind)
                    assert page.locator("#orderPanel").evaluate("x=>x.scrollWidth<=x.clientWidth+1 && x.scrollHeight<=x.clientHeight+1"),(width,kind)
                page.set_viewport_size({"width":1366,"height":768})
                page.locator("#maxQuantity").click()
                page.wait_for_function("document.querySelector('#quantity').value==='0.01'")
                page.locator("#submitOrder").click()
                page.locator("#openOrders [data-cancel-id='78']").wait_for()
                assert expected in page.locator("#openOrders").inner_text()
                assert "Armed" in page.locator("#openOrders").inner_text()
                page.locator("#openOrders [data-cancel-id='78']").click()
                page.wait_for_function("document.querySelector('#orderCount').textContent==='0'")
            page.locator("#orderType").select_option("market")
            page.locator("#buySide").click()
            assert not page.locator("#limitPriceRow").is_visible()
            page.locator("#showTape").click()
            assert page.locator("#marketTrades").is_visible()
            page.locator("#showBook").click()
            page.locator("#expandChart").click()
            assert not page.locator("#orderPanel").is_visible()
            page.keyboard.press("Escape")
            page.locator("#replayToggle").click()
            assert not page.locator("#orderPanel").is_visible()
            assert page.locator("#submitOrder").is_disabled()
            page.locator("#replayStep").click()
            page.locator("#replayToggle").click()
            page.locator("#historyToggle").click()
            page.wait_for_function("document.querySelector('#archiveLabel').textContent.includes('100 candles')")
            assert not page.locator("#orderPanel").is_visible()
            assert page.locator("#submitOrder").is_disabled()
            assert "Archive" in page.locator("#chartLabel").inner_text()
            page.locator("#archiveOlder").click()
            page.wait_for_function("!document.querySelector('#archiveNewer').disabled")
            assert "gap beside this segment" in page.locator("#archiveLabel").inner_text()
            page.locator("#archiveLive").click()
            assert page.locator("#orderPanel").is_visible()
            page.locator("#maxQuantity").click()
            page.wait_for_function("document.querySelector('#quantity').value==='0.04'")
            page.locator('[data-percent="25"]').click()
            page.wait_for_function("document.querySelector('#quantity').value==='0.01'")
            page.locator("#sellSide").click()
            assert page.locator("#quantity").input_value()==""
            page.locator("#maxQuantity").click()
            page.wait_for_function("document.querySelector('#quantity').value==='0.01'")
            page.locator("#buySide").click()
            page.locator('[data-page="automation"]').click()
            if os.environ.get("TERMINAL_SCREENSHOT"):page.screenshot(path="layout-strategies.png",full_page=True)
            page.locator("#startAuto").click()
            page.locator("#autoBanner").wait_for(state="visible")
            page.locator('[data-page="market"]').click()
            assert page.locator("#submitOrder").is_disabled()
            page.locator("#quickStop").click()
            page.locator("#autoBanner").wait_for(state="hidden")
            page.locator('[data-page="screener"]').click()
            page.locator("#screenSearch").fill("SOL")
            pin=page.locator('[data-pin-symbol="SOLUSDT"]')
            assert pin.get_attribute("aria-pressed")=="true"
            pin.click()
            assert pin.get_attribute("aria-pressed")=="false"
            pin.click()
            assert pin.get_attribute("aria-pressed")=="true"
            page.locator('[data-screen-symbol="SOLUSDT"]').click()
            page.wait_for_function("document.querySelector('#symbolTitle').textContent==='SOL' && !document.querySelector('#submitOrder').disabled")
            page.locator("#chartType").click()
            assert page.locator("#chartType").inner_text()=="Line"
            page.locator("#studyMenu summary").click()
            page.locator("#emaToggle").click()
            assert page.locator("#emaToggle").get_attribute("aria-pressed")=="true"
            page.locator("#studyMenu summary").click()
            page.locator("#chart").hover()
            page.mouse.wheel(0,-300)
            page.locator("#resetView").click()
            page.locator('[data-symbol="ETHUSDT"]').click()
            page.wait_for_function("document.getElementById('symbolTitle').textContent==='ETH' && !document.getElementById('submitOrder').disabled")
            page.locator('[data-interval="15m"]').click()
            page.wait_for_function("document.getElementById('chartLabel').textContent.includes('15m') && !document.getElementById('submitOrder').disabled")
            page.locator("#quantity").fill("0.1")
            page.locator("#submitOrder").click()
            page.wait_for_function("document.getElementById('orderStatus').textContent.includes('Filled')")
            page.locator('[data-tab="fills"]').click()
            page.wait_for_function("document.getElementById('fills').textContent.includes('ETHUSDT')")
            page.locator("#quantity").fill("2")
            page.locator("#submitOrder").click()
            page.wait_for_function("document.getElementById('orderStatus').textContent.includes('Insufficient')")
            page.locator('[data-page="research"]').click()
            page.locator("#historyTarget").select_option("25000")
            page.locator("#historyDownload").click()
            page.wait_for_function("document.querySelector('#historyJobStatus').textContent.includes('Downloading fixture')")
            page.locator("#historyCancel").click()
            page.wait_for_function("document.querySelector('#historyJobStatus').textContent.includes('Cancelled')")
            page.locator("#researchLookback").select_option("5000")
            page.locator("#runTest").click()
            page.wait_for_function("document.getElementById('researchStatus').textContent.includes('Evaluated')")
            assert "10,234.00" in page.locator("#researchMetrics").inner_text()
            if os.environ.get("TERMINAL_SCREENSHOT"):page.screenshot(path="layout-research.png",full_page=True)
            page.locator("#fast").fill("40")
            page.locator("#runTest").click()
            page.wait_for_function("document.getElementById('researchStatus').textContent.includes('Invalid')")
            page.locator('[data-page="market"]').click()
            fresh=False
            page.wait_for_function("document.getElementById('submitOrder').disabled")
            assert page.locator("#source").input_value()=="binance"
            fresh=True
            page.locator("#source").select_option("demo")
            page.wait_for_function("document.getElementById('sourceDescription').textContent.includes('Synthetic') && !document.getElementById('submitOrder').disabled")
            page.locator("#source").select_option("binance")
            page.wait_for_function("document.getElementById('sourceDescription').textContent.includes('Binance') && !document.getElementById('submitOrder').disabled")
            page.set_viewport_size({"width":390,"height":844})
            page.wait_for_timeout(500)
            assert page.evaluate("document.documentElement.scrollWidth<=window.innerWidth"),"mobile overflow"
            page.set_viewport_size({"width":1366,"height":768})
            page.locator('[data-page="performance"]').click()
            page.wait_for_function("document.getElementById('performanceSamples').textContent==='2 / 3'")
            assert page.locator("#performanceReturn").inner_text()=="+0.20%"
            assert "Incomplete marks" in page.locator("#performanceReadout").inner_text()
            assert "Estimated equity" in page.locator("#performanceCurrent").inner_text()
            assert page.locator("#performanceCanvas").evaluate("c=>c.width>300 && c.height>200")
            page.locator('[data-equity-range="7d"]').click()
            page.wait_for_function("document.getElementById('performanceSamples').textContent==='2 / 3'")
            assert page.locator('[data-equity-range="7d"]').get_attribute("aria-pressed")=="true"
            with page.expect_download() as download:
                page.locator("#exportEquity").click()
            assert download.value.suggested_filename=="paper-equity-binance-7d.csv"
            csv_text=Path(download.value.path()).read_text()
            assert "gap_before" in csv_text and "10020" in csv_text
            for width,height in [(1920,1080),(1366,768),(1024,768),(390,844)]:
                page.set_viewport_size({"width":width,"height":height})
                assert page.evaluate("document.documentElement.scrollWidth<=window.innerWidth"),(width,"portfolio")
                for panel in ["#performancePage .performance-history","#performancePage .performance-overview","#performancePage .performance-holdings"]:
                    assert page.locator(panel).evaluate("x=>x.scrollWidth<=x.clientWidth+1"),(width,panel)
            page.locator("#source").select_option("demo")
            page.wait_for_function("document.querySelector('#performanceAccount').textContent==='DEMO ACCOUNT' && document.querySelector('#performanceSamples').textContent==='0 / 0'")
            assert page.locator("#performanceEmpty").is_visible()
            assert page.locator("#exportEquity").is_disabled()
            page.locator("#source").select_option("binance")
            page.wait_for_function("document.querySelector('#performanceAccount').textContent==='BINANCE PAPER' && document.querySelector('#performanceSamples').textContent==='2 / 3'")
            assert not errors,errors
            browser.close()
    finally:server.shutdown()
    print("UI contract: persistent layouts, drawings, watchlist, chart settings, market/timeframe/source switching, order success/error, fills, stale-feed guard, backtest success/error, portfolio history/ranges/export/source separation and mobile layout passed.")

if __name__=="__main__":main()
