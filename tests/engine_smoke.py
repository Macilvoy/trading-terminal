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
    market = state["market"]
    assert len(market["candles"]) == 1000
    gen = market["generation"]
    query = f"state?generation={gen}&revision={market['history_revision']}&fill=0"
    update = api(query)
    assert update["same_fills"]
    assert len(update["market"]["candles"]) == (1 if update["tail"] else 1000)
    assert not api(f"state?generation={gen-1}&revision=0&fill=0")["tail"]
    order = {"generation": gen, "side": "buy"}
    assert market["instrument"]["quantity_step"] == "0.00000001"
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
    assert api("optimize", research)["holdout_bars"] >= 290
    new_gen = api("select", dict(market["selection"], symbol="ETHUSDT"))["generation"]
    assert new_gen != gen
    api("paper/orders", dict(order, quantity="0.001"), 400)
    wait_market(proc)
    assert api("automation/start", dict(rules, generation=new_gen))["running"]
    api("paper/orders", dict(order, generation=new_gen, quantity="0.01"), 400)
    assert not api("automation/stop", {})["running"]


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
                    check(proc)
                else:
                    state = wait_market(proc)
                    assert len(state["account"]["fills"]) == 2
                    assert not state["automation"]["running"]
            finally:
                proc.terminate()
                proc.wait(timeout=10)
        assert not (Path(data) / "binance-paper-v1.json").exists()
    print("Rust loopback integration and demo persistence passed.")


if __name__ == "__main__":
    main()
