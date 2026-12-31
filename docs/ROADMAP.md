# Roadmap

## 0.2 — Windows paper workstation

- Windows desktop window and browser launchers using the same Rust engine, local configuration and embedded interface.
- Public Binance history and selected-market trades, partial depth and candles. Explicit synthetic mode with separate persistent paper balances.
- One chart with candles, line view, zoom, pan, horizontal levels, moving averages, volume, VWAP, Bollinger bands, RSI, MACD and historical stepping.
- Timestamped watchlist and searchable 24-hour USDT screener.
- Market-order simulation with depth-aware percentage sizing, Max, cash and holdings checks, fee estimates and saved fills.
- Four long-only strategy families, CSV export, fixed-grid parameter comparisons and held-out evaluation. One optional paper runner with stale-data protection, session loss guard and manual stop.
- Offline unit, HTTP integration, desktop lifecycle and browser acceptance checks. No recurring CI workflow on main.

## Data fidelity — differential order book

- Reconcile a bounded public REST snapshot and incremental WebSocket updates, rejecting gaps and stale data.
- Verify reconciliation and reconnection using a deterministic local exchange fixture.
- Benchmark differential depth processing separately from network transit and rendering.

## Next — data fidelity and reliability

- Add exchange instrument metadata, precision and quantity filters, then test against saved public fixtures.
- Detect missing candles and repair history after reconnects. Validate sustained feed load.
- Keep independent position marks for inactive instruments. Add a configurable watchlist, paper balance settings and ledger backup/recovery.
- Measure release builds with realistic traffic. Separate feed parse, lock wait, strategy processing, persistence and screen-update timing.

## Later — analysis and simulation

- Configurable indicator periods, saved chart layouts, annotations, price alerts and multiple panes.
- Longer local history with reproducible datasets and walk-forward experiments.
- Explicit simulated resting limit orders, cancellations, partial fills and liquidity assumptions.
- Optional local research assistance outside the trading loop.

Live trading, exchange credentials, leverage and withdrawals remain outside this project scope. Any future change to that boundary requires a separate explicit request and review.
