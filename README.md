# Trading Terminal

A local Rust application for watching public Binance Spot markets, placing **simulated orders** and testing strategies. Both the Windows window and the browser use the same chart, engine and saved balances. There is no real-money order path, API key input or hosted account.

## Launch on Windows

**Using the Windows x64 ZIP** — Extract the folder and double-click `trading-terminal.exe`. This unsigned portable build requires the Microsoft Edge WebView2 Runtime. You can skip the compiler setup below.

### Build from source

Install [stable Rust for MSVC](https://rustup.rs/) and Visual Studio Build Tools with **Desktop development with C++** and a Windows SDK. The desktop window also requires the [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). Only the first build and dependency updates need to download Rust packages. Node and Python are optional test tools.

From an existing checkout, close any running copy, open PowerShell in the repository and run

```powershell
git pull --ff-only
.\start-desktop.cmd
```

For a fresh checkout, run `git clone https://github.com/Macilvoy/trading-terminal.git` and `cd trading-terminal` first. The launcher checks the normal Cargo installation directory if your PATH is out of date.

- **Desktop** builds a Windows application at `target\desktop\release\trading-terminal.exe`. Pin that file or launch it directly after building. Run the launcher again after updates. Closing the window ends the engine and strategy.
- **Browser** uses `start-terminal.cmd`, or run `cargo run --release` and visit [127.0.0.1:8765](http://127.0.0.1:8765). Closing the tab leaves the process and any strategy running. Press Ctrl+C in its console to quit.
- **Offline** starts with generated prices if you launch either executable with `--demo`. To use just the browser without connecting to Binance at startup, run `cargo run --release -- --demo`.

Only one process can use port 8765 at a time. Opening another tab connects to the same selection, portfolio and strategy. If the build cannot find Cargo, reopen PowerShell and check `cargo --version`. A blank or disconnected market is never filled in with fake prices.

## Paper limit orders

Choose **Limit** in the paper-order panel and enter your maximum buy or minimum sell price in USDT. Quantity and price must satisfy the instrument lot and tick sizes. Max/percent size uses the limit price and unreserved funds rather than visible market depth. The order reserves virtual USDT (including the assumed fee) or virtual assets, and survives restart. The **Open orders** tab shows remaining quantity and cancellation. Total balances include reservations; Available excludes them.

The active paper source keeps the selected market plus up to eight background subscriptions for open orders (prioritized) and held assets. Off-chart markets match against their own fresh synchronized depth; queued or disconnected markets remain reserved and paused. Switching sources pauses the other source’s ledger (select that source to resume or cancel its orders). On fresh opposite-side visible depth, a marketable order fills at the displayed price or better, up to the visible permitted quantity; a remainder stays open. At most one simulated execution uses each observed book snapshot, and no fill is inferred from a candle touch or queue position. Switching chart views or historical replay does not stop resting order matching. Cancel open orders before starting automated strategies. This is a local approximation, not an exchange matching engine.

## Paper stop loss and trailing stop

Select **Stop loss** or **Trailing stop** to reserve a portion of an existing simulated spot position. Both are sell-only. A fixed stop must be below the current best bid; trailing distance is 0.01–99.99% of the highest observed best bid since placement. The trailing trigger rises with new observed peaks and never falls. Use Max or a percentage to size from available assets and current bid value (not current visible depth). The preview is a current reference value, not expected proceeds.

The local worker checks fresh selected/background depth, latches the trigger when the best bid reaches or falls below it, and sells against visible bids subject to current market rules and the per-fill cap. Partial quantities remain triggered even if price recovers. Open orders show trigger, trailing peak, armed/triggered state and feed health. Cancellation releases the unfilled reserve. Trigger and peak changes persist with the ledger; a restarted terminal resumes from the last committed state. If a remaining quantity falls below instrument minimums it stays triggered until eligible or cancelled.

These orders can observe prices and execute **only while this paper terminal is running with fresh tracked data**. Offline prices, spikes between worker passes and missing depth cannot be reconstructed; the execution price can differ substantially from the trigger. They are not exchange-native orders and never place trades on Binance. Do not run an older terminal version against a ledger containing protective orders: older versions do not understand the new order type.

## First paper trade

1. **Markets** opens BTC/USDT on five-minute candles. Wait for a fresh book. Binance public uses real data. Choose **Synthetic demo** explicitly to practice offline with an independent account.
2. Choose a watchlist pair or open **Screener**, search by symbol and select a result. The selected market streams full chart data; held assets and working orders can receive depth-only background data. Watchlist quotes show a timestamped 24-hour snapshot. Pin or unpin the current pair in the Watchlist header, or use the star beside any Screener result. An unpinned selected market remains temporarily visible. The header shows the selected candle's change and the range of loaded bars.
3. Choose **Buy** and enter the quantity in base units, such as BTC. **Max** fills the highest permitted quantity. The 25%, 50% and 75% buttons are server-calculated fractions of that maximum, rounded down to the selected instrument’s quantity step. Preview the value, assumed fee and estimated cost, then click **Simulate buy**. Use **Sell** the same way.
4. Review **Positions** and **Fill history**. A sale is limited to holdings. A large position may require several sales. A market switch does not sell it.

Each account starts at 10,000 virtual USDT. The simulator uses a 0.10% fee, a 2,500 USDT per-order cap before fees, up to eight quantity decimals and the best 20 known levels per side. Automatically sized orders may shrink if the book moves, never increase above the displayed size. Editing the quantity restores exact-size behavior. Stale or invalid books disable orders. A snapshot can only be consumed once per account.

## Portfolio performance

Open **Portfolio** for the active paper account's equity, total return since its fixed 10,000 USDT initial balance, realized and unrealized P&L, simulated fees, cash (including reservations), and asset allocation. The history chart provides 1h, 24h, 7d and 30d ranges plus a CSV export of the retained observations in the selected range. Current equity uses last observed marks when some assets are untracked or stale; the valuation coverage label makes this explicit.

The Rust process samples the active account every 10 seconds while the terminal runs, keeping detailed observations for the latest two hours, then the last actual observation per five-minute bucket up to 30 days. The separate demo and Binance equity files are checkpointed approximately every 30 seconds and on graceful shutdown. No history is invented from past trades, candles or offline prices. The chart breaks at detected gaps and labels incomplete marks; sampled return and drawdown use only fully marked retained observations, so they are not continuous-time risk measures. A crash can lose uncheckpointed equity samples without losing committed paper trades. Corrupt equity files are preserved and reported, independently of the account ledger.

## Charts and research

- Scroll to zoom and drag to pan. **Draw level** places horizontal price guides. The expand button hides the book and ticket. Press Escape to leave a tool or expanded view.
- **Indicators** has a 20-bar simple moving average, a 50-bar exponential moving average that weights recent prices more heavily, Bollinger bands, volume and VWAP across loaded bars. RSI or MACD opens below the price chart.
- **Replay** freezes closed bars and steps through them without placing orders. The portfolio stays current. Return to the market before trading.
- **History** opens a read-only archive of confirmed closed candles, with Older, Newer, Latest and Live controls. Each page contains at most 1,000 consecutive candles; gaps are labeled. Manual sizing and new manual orders are blocked in Archive mode, but existing resting orders and running strategies continue on live data.
- **Research history** downloads older Binance public candles on demand (10,000, 25,000 or 50,000 target). Progress, coverage and cancellation are available; completed pages remain cached. Select a lookback for backtests and optimization. Availability depends on exchange history, missing candles and rate limits.
- **Research** compares long-only SMA, EMA, RSI and channel breakout rules against a buy-and-hold baseline. Set capital, allocation, fees, slippage and optional close-based stops or targets. Signals fill at the following open. Open holdings remain marked at the end. Export the report's executions as CSV.
- **Optimize** ranks a small fixed grid by return minus drawdown on the first 70% of closed bars. The chart shows the selected parameters on the remaining 30%. Repeatedly tuning against that result compromises the holdout.
- **Strategies** starts one opt-in paper strategy on the selected pair, starting flat. It checks new closed candles and uses a percentage of the currently permitted buy size. It uses the same simulator as manual orders. The session guard defaults to 100 USDT of simulated loss, including unrealized changes at the last midpoint. Set it to zero to disable it. It checks only when the book is fresh. The limit is a stop trigger, never a guaranteed loss ceiling.

Manual orders are disabled while a strategy runs. Stop it from any page. Switching the source, pair or interval also stops it. Stopping **leaves existing positions open**. Strategies never restart automatically.

## Chart customization

- **Indicators → Settings & layouts:** set SMA, EMA, Bollinger period/deviation, RSI, MACD fast/slow/signal and ATR periods. Studies are display-only; the Research and Strategies forms have independent parameters. RSI, MACD and ATR share one lower pane; select one at a time. VWAP is calculated over the currently loaded candle segment, not automatically reset each day.
- **Saved chart layouts:** name and save up to six chart views, including chart type, active studies, settings, zoom and expanded view. Load or delete a layout in the same dialog. Saving with an existing name replaces it. The active view is also remembered automatically; loading a layout does not select a market, change sources, balances or trading rules.
- **Draw:** choose Price level, Trendline or Fibonacci from the chart footer. Click once for a price level or two distinct candles for trendlines and Fibonacci retracement levels. The anchors use the candle's UTC time and clicked price, not screen coordinates. Escape exits drawing mode; Undo removes the most recent drawing, and Clear removes the current chart's drawings. Drawings are stored separately by source, pair and timeframe (24 per chart, 32 chart scopes); they are hidden during stepped replay to avoid showing later annotations. Archived charts allow drawings, but manual order entry remains disabled.
- **Watchlist:** keep up to 24 pinned pairs per source. Pin or unpin the selected pair or any public Screener result. The watchlist uses the same timestamped ticker snapshot and does not create additional depth subscriptions. Demo mode only permits supported synthetic pairs.

## Storage and limitations

Separate paper ledgers in `%LOCALAPPDATA%\TradingTerminal` retain balances, positions, cumulative fees, realized P&L and the last 200 fills per source. Set `TRADING_TERMINAL_DATA_DIR` to override the directory. A corrupted file causes a startup error. Back up the file before any manual recovery. Chart settings, pinned markets, drawings and named chart layouts are saved in the local browser/WebView2 profile. Desktop and normal browser profiles are independent; clearing site data removes those preferences. Replay state, research results and selected market are still session-only. The terminal does not resume strategies or submit orders from saved layouts.

Held assets are marked from their own fresh depth, including background markets; queued or disconnected assets retain their last observed mark and are labeled accordingly. Estimated equity can therefore contain stale prices. The chart shows up to 1,000 candles. Research uses up to 50,000 closed Binance candles per market/interval (up to 32 recently written keys). Reconnects reload the most recent 1,000 public candles and merge overlapping history. Older disconnected segments are retained and bounded gap repair is attempted; research uses only the newest continuous segment instead of inventing candles. Demo data is never cached with Binance data. The Binance feed reconciles incremental depth with a public REST snapshot. It detects missing update IDs and disables orders during resynchronization. The paper execution window is still limited to the best 20 known levels per side. The public exchangeInfo response supplies trading status, quantity limits, increments and market-applicable notional constraints. The simulator checks estimated book-sweep notional, not Binance’s exchange-side reference/average price, so it is not an exact exchange validator. This cannot model queue position, network latency or actual liquidity at order arrival. Simulated returns do not predict real trading results. The local frame timer excludes network and rendering time.

[Architecture and tests](docs/ARCHITECTURE.md) · [Roadmap](docs/ROADMAP.md) · [Binance market-data-only endpoints](https://github.com/binance/binance-spot-api-docs/blob/master/faqs/market_data_only.md)
