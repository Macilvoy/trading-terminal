# Roadmap

## 0.2 — Windows paper workstation

- Windows desktop window and browser launchers using the same Rust engine, local configuration and embedded interface.
- Public Binance history and selected-market trades, synchronized depth and candles. Explicit synthetic mode with separate persistent paper balances.
- One chart with candles, line view, zoom, pan, horizontal levels, moving averages, volume, VWAP, Bollinger bands, RSI, MACD and historical stepping.
- Timestamped watchlist and searchable 24-hour USDT screener.
- Market-order simulation with depth-aware percentage sizing, Max, cash and holdings checks, fee estimates and saved fills.
- Four long-only strategy families, CSV export, fixed-grid parameter comparisons and held-out evaluation. One optional paper runner with stale-data protection, session loss guard and manual stop.
- Offline unit, HTTP integration, desktop lifecycle and browser acceptance checks. No recurring CI workflow on main.

## Data fidelity — differential order book

- Reconcile a bounded public REST snapshot and incremental WebSocket updates, rejecting gaps and stale data.
- Verify reconciliation and reconnection using a deterministic local exchange fixture.
- Benchmark differential depth processing separately from network transit and rendering.

## Data fidelity — instrument rules and closed history

- Public spot exchangeInfo status, quantity increments and bounds, applicable notional filters, shared manual/automation validation and server-side percentage sizing.
- Local cache of closed public candles per market/interval, 32 recently written keys, and merge of the latest 1,000 REST candles on reconnect. Expanded retention described below.
- Reject missing/invalid instrument metadata and resynchronize on candle gaps; research never bridges missing candles.

## Paper execution — resting limit orders

- Durable limit buys and sells, distinct spot limit price/quantity/notional filters, reserved balances and price-aware sizing.
- Marketable fills at observed opposite depth with partial quantities, remainder tracking, cancellation and open-orders UI.
- Background matching is now available in the active source (see below). Protective order support is described below; passive queue modeling remains pending.

## Background markets and portfolio valuation

- Up to eight depth-only background subscriptions in the active paper source, prioritized by open orders then held assets, with fenced promotion and cancellation.
- Independent mark timestamps, per-symbol snapshot consumption, round-robin resting fills, shared REST cooldown and visible subscription status.
- Queue markets beyond the cap and pause the inactive source; wider market coverage remains pending.

## Paper execution — protective orders

- Sell-only fixed best-bid stop loss and percent trailing stop; shared reservations, quantity sizing, durable peak/trigger state, partial market-style fills and cancellation.
- Selected and background market support, explicit stale/queued/triggered UI, no fill inference from unavailable or historical prices.

## Portfolio performance

- Dedicated portfolio dashboard with current account equity, P&L, lifetime return, cash and allocation by asset.
- Bounded source-separated 10-second equity observations for two hours, compacted to five-minute observations for up to 30 days, with atomic checkpoints, explicit gaps and incomplete-mark coverage.
- Selected-period sampled return/drawdown, 1h/24h/7d/30d ranges, and CSV export of retained observations.

## Extended historical research

- Up to 50,000 confirmed public candles per market/interval, retaining older disconnected segments; automatic bounded cached gap repair on reconnect.
- On-demand 10k/25k/50k historical downloads with progress, cancellation, rate-limit cooldown and generation fencing.
- Read-only archive pages with gap markers and latest/older/newer navigation; research lookback controls on the newest continuous segment.

## Chart workspace customization

- Configurable SMA, EMA, Bollinger, RSI and MACD periods, Bollinger deviation and a Wilder ATR lower-pane study.
- Persistent current chart view and up to six named layouts, including mode, indicators, zoom and expanded state; no changes to engine selection or trading rules.
- Source/pair/timeframe-scoped price levels, trendline segments and Fibonacci retracements with UTC time/price anchors, undo and clear.
- Persistent source-separated watchlists (24 pins each), pin via selected market or Screener; no additional depth connections.

## Next — data fidelity and reliability

- Validate sustained live feed load, backfill while connected, and target-PC latency.
- Add paper balance settings and ledger backup/recovery.
- Measure release builds with realistic traffic. Separate feed parse, lock wait, strategy processing, persistence and screen-update timing.

## Later — analysis and simulation

- Price alerts, additional annotation tools and multiple simultaneous study/chart panes.
- Reproducible research datasets and walk-forward experiments.
- More realistic passive liquidity/queue assumptions, conditional buy entries and linked orders.
- Optional local research assistance outside the trading loop.

Live trading, exchange credentials, leverage and withdrawals remain outside this project scope. Any future change to that boundary requires a separate explicit request and review.
