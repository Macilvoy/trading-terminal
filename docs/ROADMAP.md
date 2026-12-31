# Development roadmap

Scope: a standalone, no-subscription local trading research application, not a visual clone of another product and not a guaranteed-profit bot.

## M0 — initial implementation (current)

- [x] Rust/Axum skeleton and loopback server
- [x] Public Binance Spot REST and WebSocket adapter (default), explicit offline synthetic mode; no automatic fallback
- [x] Candles/line chart, scrolling, panning, timeframes, price overlays, volume
- [x] Partial depth and recent trade display
- [x] Decimal paper ledger, market depth sweep, fee model, stale data and notional checks
- [x] Separate demo/public-feed accounts, cash, positions, fills
- [x] Closed-candle SMA replay and buy-and-hold comparison
- [x] Windows launcher, docs, unit test definitions, Node UI contract tests
- [ ] Native compilation and Cargo.lock; successful Rust unit tests
- [ ] Actual browser acceptance and Binance connectivity on Windows
- [ ] Initial release-mode latency measurements

## M1 — reliable data foundation

- Exchange exchangeInfo precision/filters and instrument metadata
- Snapshot + differential depth synchronization, duplicate/gap recovery, reconnect and replay fixtures
- Independently subscribed markets and consistent order book/trade timestamps
- Durable local storage (evaluate SQLite for metadata/ledger and Parquet for bulk events)
- Session persistence and restart recovery; configurable paper balance
- Bounded queues, backpressure, explicit connection states, rate-limit handling, health/latency percentiles
- Automated tests with offline fixtures and controlled live smoke tests

## M2 — market analysis workspace

- Multi-market screener, watchlists, searchable pairs, market statistics
- Advanced zoom/pan, crosshair improvements, drawing and annotation tools
- RSI/MACD/Bollinger and indicator settings, multi-pane and multi-chart layouts
- Market alerts, historical downloads and replay controls
- Consider integrating permissively licensed Lightweight Charts if it materially improves interaction; preserve an original interface

## M3 — strategy research and simulation

- Strategy interface and deterministic event-driven replay shared with paper engine
- Multiple strategies with configurable risk constraints; paper-only automated execution
- Limit-order model, partial fills, cancellation, fees, slippage and configurable exchange rules
- Parameter experiments, out-of-sample/walk-forward tests, explicit train/test boundaries, reproducible datasets
- Research reports with trade attribution, drawdown, baseline and latency profiles
- Independent event ingestion/strategy and UI load stress tests

## M4 — advanced execution, optional

Only after M1–M3 validation and explicit user authorization: Binance Spot testnet adapter, idempotent order lifecycle, credential isolation through OS keychain, order reconciliation, clock-offset calibration, disconnect/kill switch and failure handling. No real-money order submission until explicitly requested and separately reviewed.

Do not assume that low internal latency is equivalent to competitive high-frequency trading. Network/venue latency and realistic execution costs must be measured.

## M5 — optional local AI research

Use a local LLM only as a research assistant for proposed strategies, report interpretation, and experiments. Never put LLM decisions in time-critical execution or allow an AI to activate real-money trading autonomously.

## Exit criteria

Each milestone needs documented acceptance tests, Windows build instructions, measured behavior where performance claims are made, an updated roadmap, and a clear distinction between simulated and real data.
