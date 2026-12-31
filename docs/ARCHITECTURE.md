# Architecture

## Design principles

- Windows-first, single machine, local-first. Avoid distributed components, paid infrastructure and mandatory AI calls.
- Rust owns the feed, normalized market state, simulation, decimal ledger and research.
- A native executable serves an embedded browser workspace on loopback. No frontend build tooling or CDN is required.
- The UI polls a bounded snapshot about every 400 ms; the market adapter continues processing independently. HTTP handlers clone bounded snapshots under a short lock and serialize outside it. This is a deliberately small baseline, not a proven low-latency architecture.
- Distinguish monotonic processing time, local receive time, market snapshot freshness, and exchange/network latency. The local frame metric includes message parse and state update up to assignment; it excludes network time, exchange processing and subsequent response rendering.
- Market selection uses an incrementing generation. Reconfiguration replaces market data immediately, cancels previous work through a Tokio watch channel, and rejects late-generation updates/orders.
- Default to Binance public market data on launch; demo is an explicit offline fixture mode. If Binance is unavailable, remain on Binance, show reconnecting/stale status, and disable paper orders. Do not substitute generated prices.
- For Binance: a REST candle seed, combined public WebSocket subscription for `depth20@100ms`, `trade`, and `kline_<interval>`; fixed symbol/timeframe allowlist, partial depth replacement, stale-book guard, timeout, reconnect backoff, rate-limit cooldown and ping/pong.
- The simulator receives a copy of the current validated book inside the state lock. Execution is atomic: either a full simulated market order or an error. Decimal amounts, cash, fee and position basis are tracked separately; history is bounded; demo and public-feed accounts are isolated.
- Backtesting uses copied closed candles and runs after releasing the market state lock. A separate historical/event replay engine should replace this small candle-only routine when advanced strategies are implemented.
- All assets are served from the executable. Loopback bind, Host allowlist, custom request header on mutations, no CORS, and a restrictive CSP are baseline local-web safeguards. No external API credentials are accepted.
- No live-order adapter exists, so switching to Binance public data cannot interact with a Binance account.

## API contract

- `GET /api/state`: market selection/generation, candles, depth, trades, local timing, freshness, isolated account snapshot, known pairs, fee and notional assumptions.
- `POST /api/select`: {source, symbol, interval}. Returns generation.
- `POST /api/paper/orders`: {side, quantity: decimal string, generation}. Returns fill or error. Requires current fresh depth.
- `POST /api/backtest`: {generation, fast, slow, capital, fee_bps, slippage_bps}. Returns a research report and equity points.
- Mutation clients must send `Content-Type: application/json` and `X-Terminal-Request: 1`.
- Monetary fields from the simulator are decimal strings; chart historical OHLCV and research statistics are floating-point. UTC timestamps are Unix milliseconds.

## Performance work

Do not claim sub-millisecond performance solely because the code is Rust. Baseline target for local normalized event-to-book update: p99 under 1 ms on the user's Windows PC. Measure parsing, update, strategy, risk, queue, UI workload and network independently; record hardware, build, feed rate, duration and percentiles. Avoid allocating or serializing UI data in a future latency-critical strategy loop. The initial shared mutex is acceptable for a small single-market paper prototype; profile contention before moving to dedicated event queues or lock-free snapshots.

## Validation gates

First run: `cargo fmt --check` after formatting, `cargo test`, release build and the manual demo/public-feed smoke path. Add state-transition/HTTP integration tests and adverse feed fixtures before real-money execution is even considered. Native build, integration, live connectivity and latency are not yet verified in the authoring environment.
