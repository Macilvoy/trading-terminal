"""Exercise the built Rust binary over loopback, with a temporary synthetic ledger only."""
import json
import os
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from decimal import Decimal
from pathlib import Path

BASE = "http://127.0.0.1:8765/api/"


def api(path, payload=None, expected=200):
    req = urllib.request.Request(BASE + path)
    if payload is not None:
        req.add_header("Content-Type", "application/json")
        req.add_header("X-Terminal-Request", "1")
        req.data = json.dumps(payload).encode()
    try:
        with urllib.request.urlopen(req, timeout=3) as resp:
            assert resp.status == expected, (path, resp.status, expected)
            return json.load(resp)
    except urllib.error.HTTPError as exc:
        assert exc.code == expected, (path, exc.code, exc.read())
        return json.load(exc)


def wait_market(proc):
    for _ in range(100):
        assert proc.poll() is None, "Terminal exited before opening the demo"
        try:
            state = api("state")
            assert state["market"]["selection"]["source"] == "demo"
            if state["fresh"]:
                return state
        except urllib.error.URLError:
            pass
        time.sleep(0.1)
    raise RuntimeError("No demo feed")


def check(proc):
    state = wait_market(proc)
    for _ in range(60):
        history=api("portfolio?source=demo&range=24h&full=true")
        if history["saved_at"] is not None:break
        time.sleep(.1)
    else:raise AssertionError("Initial equity observation not checkpointed")
    assert history["source"]=="demo" and history["samples"]>=1
    initial_sample=history["points"][0]
    assert Decimal(initial_sample["equity"])==Decimal("10000")
    assert api("portfolio?source=binance&range=24h")["samples"]==0
    market = state["market"]
    assert len(market["candles"]) == 1000
    gen = market["generation"]
    archive = api(f"history/page?generation={gen}")
    assert 1 <= len(archive["bars"]) <= 1000
    assert all(c["closed"] for c in archive["bars"])
    assert archive["selection"]["source"] == "demo"
    assert market["history_total"] == market["research_bars"]
    api(f"history/page?generation={gen-1}", expected=400)
    api("history/start", {"generation":gen,"target":10000}, 400)
    query = f"state?generation={gen}&revision={market['history_revision']}&fill=0"
    update = api(query)
    assert update["same_fills"]
    assert len(update["market"]["candles"]) == (1 if update["tail"] else 1000)
    assert not api(f"state?generation={gen-1}&revision=0&fill=0")["tail"]
    order = {"generation": gen, "side": "buy"}
    assert market["instrument"]["quantity_step"] == "0.00000001"
    reserve=api("paper/limit", dict(order, price="1", quantity="100"))
    reserved=api("state")["account"]
    assert Decimal(reserved["reserved_cash"]) == Decimal("100.1")
    assert Decimal(reserved["cash"]) == Decimal("10000")
    assert Decimal(reserved["available_cash"]) == Decimal("9899.9")
    api("paper/cancel", {"id":reserve["id"],"generation":gen})
    assert Decimal(api("state")["account"]["reserved_cash"]) == 0
    size = api("paper/max", order)["quantity"]
    quarter = api("paper/max", dict(order, percent=25))["quantity"]
    assert Decimal(0) < Decimal(quarter) <= Decimal(size) / 4 + Decimal("0.0001")
    api("paper/max", dict(order, percent=101), 400)
    assert Decimal(size) > 0
    fill = api("paper/orders", dict(order, quantity=size, use_max=True))
    assert Decimal(fill["quantity"]) <= Decimal(size)
    assert 0 < Decimal(fill["notional"]) <= 2500
    assert not api(query)["same_fills"]
    rules = dict(generation=gen, strategy="sma", fast=10, slow=30, loss_limit="100")
    api("automation/start", rules, 400)
    time.sleep(0.4)
    sell = dict(order, side="sell")
    sell_size = api("paper/max", sell)["quantity"]
    assert Decimal(sell_size) > 0
    # Sale may be capped if the simulated market moved up after the purchase.
    api("paper/orders", dict(sell, quantity=sell_size, use_max=True))
    research = dict(rules, capital=10000, fee_bps=10, slippage_bps=5)
    assert api("backtest", research)["bars"] >= 960
    assert 100 <= api("backtest", dict(research, lookback_bars=150))["bars"] <= 150
    api("backtest", dict(research, lookback_bars=50001), 400)
    assert api("optimize", research)["holdout_bars"] >= 290
    # Crossing limit executes at visible asks, not at the submitted worse limit.
    best = Decimal(api("state")["market"]["book"]["asks"][0]["price"])
    price = str((best * 2).quantize(Decimal("0.00000001")))
    crossing = api("paper/limit", dict(order, price=price, quantity="0.001"))
    for _ in range(60):
        a=api("state")["account"]
        matching=[f for f in a["fills"] if f.get("order_id")==crossing["id"]]
        if matching and not any(o["id"]==crossing["id"] for o in a["open_orders"]):break
        time.sleep(.1)
    else:raise AssertionError("Crossing limit did not fill")
    assert sum(Decimal(f["quantity"]) for f in matching)==Decimal("0.001")
    assert all(Decimal(f["price"])<=Decimal(price) for f in matching)
    protective=dict(generation=gen,side="sell",kind="stop_loss",value="1",quantity="0.0004")
    api("paper/protection",dict(protective,side="buy"),400)
    api("paper/protection",dict(protective,value="1000000000"),400)
    maximum=api("paper/max",dict(sell,protective=True))["quantity"]
    assert Decimal(maximum)>=Decimal("0.001")
    stop=api("paper/protection",protective)
    trail=api("paper/protection",dict(protective,kind="trailing_stop",value="90"))
    assert stop["protection"]["kind"]=="stop_loss"
    assert trail["protection"]["kind"]=="trailing_stop"
    assert Decimal(api("state")["account"]["available_assets"]["BTCUSDT"])>=Decimal("0.0002")
    api("paper/cancel",{"id":trail["id"],"generation":gen})
    prior_mark_time=api("state")["account"]["positions"]["BTCUSDT"]["mark_time"]
    new_gen = api("select", dict(market["selection"], symbol="ETHUSDT"))["generation"]
    assert new_gen != gen
    api("paper/orders", dict(order, quantity="0.001"), 400)
    wait_market(proc)
    for _ in range(80):
        s=api("state")
        track=s["tracking"].get("BTCUSDT",{})
        if track.get("status")=="live" and track.get("background") and s["account"]["positions"]["BTCUSDT"]["mark_time"]>prior_mark_time:break
        time.sleep(.1)
    else:raise AssertionError("Off-chart holding did not receive a fresh background mark")
    api("automation/start",dict(rules,generation=new_gen),400)
    api("paper/cancel",{"id":stop["id"],"generation":new_gen})
    assert api("automation/start", dict(rules, generation=new_gen))["running"]
    api("paper/orders", dict(order, generation=new_gen, quantity="0.01"), 400)
    assert not api("automation/stop", {})["running"]
    api("paper/limit", {"generation":new_gen,"side":"buy","price":"1","quantity":"100"})
    btc_gen=api("select",dict(market["selection"],symbol="BTCUSDT"))["generation"]
    wait_market(proc)
    api("paper/protection",dict(protective,generation=btc_gen,kind="trailing_stop",value="90"))
    for _ in range(140):
        history=api("portfolio?source=demo&range=1h")
        latest=history["latest"]
        if latest["time"]>initial_sample["time"] and latest["positions"]>=1 and latest["live_positions"]==latest["positions"]:break
        time.sleep(.1)
    else:raise AssertionError("Equity history did not observe the marked portfolio")
    assert Decimal(latest["cash"])<Decimal("10000")
    assert history["samples"]>=2
    assert history["period_return_pct"] is not None
    return initial_sample["time"]



def main():
    binary = Path(sys.argv[1]).resolve()
    try:
        api("state")
    except urllib.error.URLError:
        pass
    else:
        raise RuntimeError("Close your existing terminal before running this isolated test")
    with tempfile.TemporaryDirectory() as data:
        env = dict(os.environ, TRADING_TERMINAL_DATA_DIR=data)
        for attempt in range(2):
            proc = subprocess.Popen([str(binary), "--demo"], env=env)
            try:
                if not attempt:
                    initial_time=check(proc)
                else:
                    state = wait_market(proc)
                    history=api("portfolio?source=demo&range=30d&full=true")
                    assert any(p["time"]==initial_time for p in history["points"])
                    assert api("portfolio?source=binance&range=30d")["samples"]==0
                    assert len(state["account"]["fills"]) == 3
                    assert len(state["account"]["open_orders"]) == 2
                    assert state["account"]["open_orders"][0]["symbol"] == "ETHUSDT"
                    assert state["account"]["open_orders"][1]["protection"]["kind"] == "trailing_stop"
                    assert Decimal(state["account"]["open_orders"][1]["remaining"])==Decimal("0.0004")
                    assert Decimal(state["account"]["reserved_cash"]) == Decimal("100.1")
                    for _ in range(80):
                        state=api("state")
                        track=state["tracking"].get("ETHUSDT",{})
                        if track.get("status")=="live" and track.get("background") and track.get("limit_ready"):break
                        time.sleep(.1)
                    else:raise AssertionError("Restart did not track off-chart resting order")
                    api("paper/cancel",{"id":state["account"]["open_orders"][0]["id"],"generation":state["market"]["generation"]})
                    assert Decimal(api("state")["account"]["reserved_cash"]) == 0
                    api("paper/cancel",{"id":state["account"]["open_orders"][1]["id"],"generation":state["market"]["generation"]})
                    assert not api("state")["account"]["open_orders"]
                    assert not state["automation"]["running"]
            finally:
                proc.terminate()
                proc.wait(timeout=10)
        assert not (Path(data) / "binance-paper-v1.json").exists()
        assert not (Path(data) / "binance-equity-v1.json").exists()
        assert (Path(data) / "demo-equity-v1.json").exists()
    print("Rust loopback integration and demo persistence passed.")


if __name__ == "__main__":
    main()
