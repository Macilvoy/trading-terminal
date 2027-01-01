# Architecture and verification

## Windows and browser lifecycle

The executable embeds the HTML, JavaScript and CSS at compile time. Axum listens only on 127.0.0.1:8765. The HTTP layer checks the Host header, disallows cross-origin scripting and requires a custom request header on mutations. No exchange credentials or private APIs are used. Other processes on the computer are in the local trust boundary.

The optional Windows `desktop` feature creates a Tao window and Wry WebView2 on the main thread. Top-level navigation stays on the terminal home page. Tokio workers process the market feed and serve UI requests. The window and browser builds share a single codebase. Closing the desktop window requests server shutdown and waits on the execution gate before stopping automation. In browser mode the Rust console owns the process lifetime.

## Market data and refresh

`src/market.rs` maintains a single active selection. Initial generation is based on startup time. Each source, pair or interval switch increments it, clears the book and history and wakes a Tokio watch receiver to replace the feed task. Late updates and orders must carry the current generation.

The default adapter loads up to 1,000 public Binance Spot klines, then subscribes to trades, kline updates and the 100 ms incremental depth stream. It waits for the first depth event before requesting a public REST snapshot of up to 1,000 levels per side. Incoming depth events are buffered during that request (at most 512 events and 100,000 level changes). `src/depth.rs` discards pre-snapshot or duplicate updates, verifies continuity against the final update ID, and updates price quantities in ordered decimal maps. Zero quantity removes a price. It publishes only the best 20 known levels per side, and only after a continuous stream bridges the snapshot. Truncated snapshot boundaries are tracked, and the book is discarded if the known region no longer covers that execution window. Each map has a 10,000-level cap. A malformed, crossed or gapped book disables execution and triggers a fresh connection and snapshot with backoff. A book with no new depth update for three seconds is stale, even if trades are still arriving. Reconnection also reloads candle history. See [Binance local order book procedure](https://github.com/binance/binance-spot-api-docs/blob/master/web-socket-streams.md#how-to-manage-a-local-order-book-correctly). The last REST bar is excluded from research until confirmed. Only explicit demo selection or the --demo flag enables generated prices.

The screener caches public ticker results independently for at least 30 seconds and respects rate-limit cooldowns. Up to 500 USDT rows are sorted by quote volume. The watchlist uses periodic ticker snapshots, independent of the selected instrument's book. The UI requests updates after about 180 ms on the active market, 450 ms in research or replay, and one second while hidden or disconnected. These are delays between requests. Network, scheduling, parsing and rendering add time.

The normal state response contains the entire chart and saved fills. Clients may supply generation, revision and fill query parameters. A matching history revision returns only the current candle with tail=true. Backfills, corrections to older bars and new buckets invalidate the prefix. A matching fill id returns same_fills=true with an empty fills array. The browser verifies the generation, revision and last bar timestamp before merging. Errors force a full resync. The Rust market loop processes messages independently of UI polling.

## Paper broker and strategy

`src/paper.rs` walks opposite-side depth with decimal amounts. Max searches integer units of 0.00000001 against available depth, account limits, fees and the per-order notional cap. An untouched automatic size may shrink on submit. Manual quantities are executed in full or rejected. The simulator blocks repeat use of the same book snapshot. Only the active symbol's midpoint is updated. An inactive position can be stale.

An async execution gate serializes selection changes, strategy controls and simulated orders. The simulator prepares a candidate account from fresh depth. A blocking worker writes and syncs a temporary ledger and renames it before publishing the account. Feed processing can continue during that write. A disconnected HTTP client cannot cancel an in-progress commit. Each source has a separate JSON file. The last consumed snapshot id is process-local.

Automation starts flat in the selected market. A 300 ms task checks the session loss guard against realized P&L since start plus the active position's marked value minus cost. It evaluates strategy signals and optional per-position exits on the newest closed bar at most once per bar. Stale books pause the runner. A recovery evaluates the latest new closed candle, without replaying missed orders. Stopping never automatically liquidates a position.

`src/research.rs` uses the same signal rules, with a different execution model. Research evaluates closed bars using floating-point calculations, a percentage of capital, fees and slippage, with simulated fills at the next open. The optimizer runs on a bounded grid with a common training start. Holdout starts with fresh capital and can use prior bars for indicator warmup. Both endpoints copy candle data and move CPU work to blocking workers.

## Local interface

All POST requests require JSON and the header `X-Terminal-Request: 1`. Monetary fields in the broker are decimal strings. Times are Unix milliseconds in UTC.

| Method | Route | Purpose |
| --- | --- | --- |
| GET | /api/state | Market, account, strategy and refresh cursors |
| GET | /api/screener | Cached public 24-hour ticker rows and timestamp |
| POST | /api/select | Set source, symbol and interval |
| POST | /api/paper/max | Return available quantity for side and generation |
| POST | /api/paper/orders | Simulate side and quantity for generation, with optional use_max |
| POST | /api/backtest | Evaluate rules and research assumptions |
| POST | /api/optimize | Rank training parameters and evaluate selected holdout |
| POST | /api/automation/start | Validate generation, strategy rules and optional loss_limit in USDT |
| POST | /api/automation/stop | Stop the active runner |

## Verification on Windows

Close other terminal processes first. The integration checks use temporary data folders and explicit demo mode.

```powershell
cargo test --all-features
cargo build
python tests/engine_smoke.py target/debug/trading-terminal.exe
cargo build --features desktop
.\tests\desktop_smoke.ps1
node --test tests/ui_logic.test.cjs
python -m pip install playwright
python -m playwright install chromium
python tests/ui_contract.py
```

The Rust unit suite includes a local mock exchange using real HTTP and WebSocket connections to verify sequence bridging, gap invalidation and recovery. The engine test exercises the actual binary, including restarting it and verifying saved simulated fills. The desktop smoke test opens and closes a native window and checks the demo feed. It does not inspect WebView pixels. The browser test uses deterministic mock endpoints. Set CHROMIUM_PATH to an installed browser executable or TERMINAL_SCREENSHOT to a screenshot path if desired.

For a manual live check, start without --demo, verify **Binance connected**, watch the book and trades change, select a different interval, then interrupt the network and confirm that paper orders disable. Reconnect and verify history reload. This check depends on the machine and network used.

For a local microbenchmark, run `cargo test --release benchmark_diff_depth -- --ignored --nocapture`. This times synthetic differential JSON parsing, reconciliation against 1,000 levels per side and extraction of the top 20. The previous `benchmark_partial_depth` test remains as a comparison fixture. It cannot measure Binance round trips, chart display latency, or full simulated execution. The UI's local frame timer similarly excludes transit and rendering. Report the build, machine, workload and percentile distribution with any performance claims.

For JavaScript-only profiling, set `$env:TERMINAL_UI_BENCH='1'` before running the Node tests. This adds 40 warm-up passes and 200 measured updates using 1,000 candles and 40 book levels with a stub DOM and no real drawing. Use browser performance tools on the target PC for rendering and end-to-end timings.

### Depth reconciliation validation (2026-12-31)

One-off Windows x64 hosted runner, Cargo release profile, 100,000 synthetic depth events with two bid changes and two ask changes per event. Snapshot contains 1,000 levels on each side. JSON parse, validation, map update and best-20 extraction measured together: p50 **3.2 µs**, p95 **5.0 µs**, p99 **5.6 µs**. These results exclude exchange/network delay, real feed contention, account persistence and rendering. The 17 Rust tests (2 opt-in benchmarks ignored by default), engine integration and 15 JS tests passed. Real Binance connectivity remains a manual acceptance check.

Validation run: https://github.com/Macilvoy/trading-terminal/actions/runs/53007615189


### Instrument rules and closed-candle cache

Before a Binance session can publish executable depth, it loads public exchangeInfo for the exact symbol and verifies TRADING, spot USDT market-order support, base precision, PRICE_FILTER, LOT_SIZE and MARKET_LOT_SIZE. Quantity alignment intersects nonzero steps on the simulator’s eight-decimal grid; zero market-step disables that additional grid. All manual and automated orders share the Decimal quantity and notional checks, including the local 2,500 USDT cap. Max searches integer step counts and percentages are rounded down on the server. Old ledger dust is preserved, not silently sold or rounded up. Market-order notional uses the simulated sweep of visible depth, not the exchange’s average/reference price; price tick is informational because market orders submit no price. Rules are refreshed at session start/reconnect, not continuously. References: https://developers.binance.com/docs/binance-spot-api-docs/filters and https://developers.binance.com/docs/binance-spot-api-docs/faqs/market_data_only.

Binance research uses a distinct, shared immutable vector of up to 10,000 contiguous closed bars, while chart snapshots retain the 1,000-bar chart window. REST overlaps update the cache; only the latest contiguous run is retained. A detected live gap invalidates execution and restarts the REST/WS session. A gap outside the latest 1,000 REST bars drops the disconnected older segment rather than fabricating history. The cache stores only public closed Binance candles under history-v1 in the same data directory, never demo candles. One bounded 16-item queue hands immutable snapshots to a serial blocking writer using synced temp-file replacement; 32 keys and 4 MiB per file are enforced. Cache failure does not block the feed and a skipped checkpoint can be repaired on reconnect. Corrupt cache entries are disposable and rebuild from REST; paper ledgers are unaffected. Graceful shutdown stops the producer and drains queued writes. Backtests use the available contiguous segment, not exchange-side execution or a complete historical dataset. Long-gap pagination and live-network acceptance are still pending.

Validation (2027-01-01): Windows x64, stable Rust MSVC, locked dependencies and all desktop features. 23 Rust tests passed (2 opt-in benchmarks ignored), including the deterministic local exchange fixture with depth gaps, candle-gap reconnects and persisted closure; the standalone build, loopback engine and ledger integration, 15 JavaScript tests, and Chromium UI contract at six viewport sizes passed. The first browser run caught order-panel overflow at 1366×768; the compact sizing row passed the retest. Live Binance connectivity remains unverified in this environment. Validation run: https://github.com/Macilvoy/trading-terminal/actions/runs/53074805347


### Resting limit execution

The source-specific ledger has backward-compatible defaulted open-order and order-ID fields; reservations are derived from the remaining quantity rather than separately mutating cash and asset balances. Buy reserve = limit × remaining plus the assumed fee, sell reserve = remaining base units. Market and limit sizing and execution use available rather than total balances. Acceptance and cancellation serialize through the existing execution gate and commit only after the synced ledger write. Limit-specific PRICE_FILTER, LOT_SIZE and notional bounds are distinct from market-only filters. The local 2,500 USDT submission cap applies to the limit's posted notional; a favorable sell execution can realize more. Percentage sizing searches exact quantity steps. Limit fragment fees use unrounded decimal arithmetic to avoid overdraw from repeated fragment rounding; existing market fees retain eight-decimal rounding.

The resting worker checks fresh selected or background market depth at 100 ms intervals, outside the market-data receiving task. It fills the first eligible order using visible opposite-side levels at its limit or better, floors the aggregate visible quantity to the current quantity step, and consumes one observed snapshot key shared with manual/strategy execution. It never equates a trade print or candle touching a price to execution. This bounded crossing-only approximation does not simulate exchange queue position, unseen liquidity or independent passive fills; observed depth may reappear on later snapshots. Partial fills can be below submission minimum size. Orders without fresh tracked depth remain reserved and paused, including after restart until a selected or background session has synchronized. Switching paper sources pauses the inactive ledger. Cancellation works even when the feed is stale; the generation guard prevents accidental cross-account cancellation. Automation is blocked while open orders exist in its ledger. Storage failure leaves an uncommitted fill unchanged and displays an error. Protective orders use a separate trigger and market-style execution path (below).

Validation (2027-01-01): Windows x64, stable Rust MSVC, locked dependencies and all desktop features. 26 Rust tests passed (2 opt-in benchmarks ignored), including partial fills, improvement, reservation isolation and old-ledger migration. The standalone build, loopback integration (crossing limit fill, cancellation, restart persistence), all 16 JavaScript tests, and Chromium UI acceptance passed. Browser tests cover six market-order and three limit-order viewport sizes, valid tick input, submission and cancellation. A first browser run exposed the native number-input step-base issue and the corrected run passed. Live Binance connectivity and latency on the target PC remain unverified. Validation run: https://github.com/Macilvoy/trading-terminal/actions/runs/53076801365


### Background subscriptions and independent marks

The selected chart feed carries depth, trades and candles. A separate supervisor keeps up to eight additional depth-only workers for distinct symbols in the active paper source, prioritizing open orders then held assets. It reconciles the desired set every 500 ms, starts at most one new worker per tick, and uses the same exchangeInfo and differential depth reconciliation code (no kline requests or trade streams for background workers). Each subscription receives a unique engine generation. Promoting a market to the selected chart, changing source or removing its last order/holding fences the old worker before socket cancellation; the supervisor's JoinSet owns and aborts children on shutdown. A market is ineligible for fills until metadata and a bridged snapshot are fresh. Rate-limit cooldowns from instrument, chart-history and depth snapshot REST requests are shared across these workers. Connections retain per-worker bounded buffers, exponential backoff and the existing known-top-20 rules. This is bounded, not unrestricted all-market ingestion: beyond the eight background slots, markets queue and retain reservations/last marks; the other paper source pauses entirely.

Fresh depth changes mark only the corresponding asset, with the actual last-book receipt time. A ledger commit merges any newer in-memory marks and refreshes all fresh relevant books, so disk writes cannot roll back another asset's valuation. Equity includes the last observed marks of markets that are queued or stale; the UI explicitly displays live coverage and resting-order feed status.

Resting matching checks selected and background books in round-robin order every 100 ms, skipping unavailable or nonmarketable orders before cloning the ledger. At most one durable account commit (with at most one fill and any protective-state updates for that market) occurs per pass using the existing execution gate; feed tasks never wait for ledger I/O. The consumed snapshot state is per symbol, shared by manual, strategy and resting execution; Binance uses its symbol update ID independent of chart/subscription generation (non-increasing IDs cannot execute twice), while demo IDs are scoped to unique subscription generations. The bounded session tracking map permits at most 4,096 distinct executed symbols. Demo workers seed their synthetic midpoint from the previous observed midpoint on a selected/background handover. Switching charts can briefly pause a market while its depth is resynchronized; missing liquidity is not reconstructed, and the selected chart's strategies remain selected-only. Simulated matching is still crossing-only and does not represent exchange queue position or real latency.

Validation (2027-01-01): Windows x64, stable Rust MSVC, locked dependencies and all desktop features. 30 Rust tests passed (2 opt-in benchmarks ignored), including independent background depth reconciliation, off-chart execution, gap invalidation, per-symbol snapshot consumption and subscription prioritization. The standalone build, loopback executable integration (including off-chart marking and restart tracking), 17 JavaScript tests and the Chromium UI contract all passed. This was a deterministic validation, not a live Binance load or target-PC latency test. Validation run: https://github.com/Macilvoy/trading-terminal/actions/runs/53078113481


### Protective paper orders

The existing bounded open-order ledger adds an optional protection state (older limit-only ledgers load unchanged). Only local sell-side protection is supported, requiring available assets and current market metadata. A fixed stop must be positive, tick-aligned and below the fresh best bid; the trailing percentage is 0.01–99.99 with two decimals. Its price is derived from the peak best bid rather than an exchange stop-order filter. Submission and Max size check the reference best-bid notional, current market quantity constraints and local cap, without requiring immediate visible liquidity. Assets are reserved identically to limit sells. Cancel protection before downgrading to versions that cannot read this new type.

The resting worker samples the latest fresh book of each eligible market in round-robin order, with a 100 ms sleep between passes and at most one committed state transition per pass. All armed stops in a processed symbol observe the best bid together. A trailing peak rises monotonically and its trigger derives exactly from peak × (1 − percentage/100); a trigger latches when bid is at or below the stop. Peak and trigger changes are saved via the existing execution gate and durable ledger commit, not from feed tasks. A trigger can latch even when another simulated execution used that snapshot. Within a market, eligible triggered protective sells take priority over crossing limits. Triggered fragments walk available bid levels under current market quantity and notional constraints and the local 2,500 USDT per-fill cap. Residual quantity stays latched after price recovery or restart, including when a minimum quantity/notional prevents further execution. No passive liquidity assumption is used. Cancellation releases the remaining reservation.

The detector observes sampled fresh depth, not every incoming frame; actual checks may be slower with several active markets, ledger I/O or reconnects, and unseen peaks/trigger crossings are not recoverable. This is not exchange-side protection, a guaranteed execution price, a stop-limit order or an OCO order. No live credentials or order endpoints are involved.

Validation (2027-01-01): Windows x64, stable Rust MSVC, locked dependencies and all desktop features. 33 Rust tests passed (2 opt-in benchmarks ignored), including fixed-stop gap execution, partial fills, trailing peak persistence, trigger latching after snapshot consumption, blocked minimum-notional fragments, and the deterministic background exchange fixture. The standalone build, actual executable loopback and restart integration, 18 JavaScript tests and Chromium UI contract all passed, including stop-loss and trailing-stop entry, server-side sizing, cancellation and responsive layouts. Real Binance load and target-PC latency remain unverified. Validation run: https://github.com/Macilvoy/trading-terminal/actions/runs/53078886775


### Equity history and portfolio analytics

A separate tracker samples only the active paper source at ten-second intervals, with immediate first observation. The engine lock is held only to read account cash, equity, realized P&L, fees and fresh-position coverage across selected and background feeds; this does not clone fills, alter execution state or perform disk I/O. The active source may be cash-only (fully marked even when the public feed is unavailable); held assets with stale, queued or disconnected books use the last committed mark and reduce coverage. The tracker starts a new segment after restart or a sampled source change; elapsed gaps over 30 seconds and incomplete valuations also break the chart. It does not infer missing observations or replay historical asset marks.

Each source retains the latest two hours of ten-second observations and then the last actual observation per five-minute UTC bucket for up to 30 days (hard cap 9,400 points per source, 8 MiB per file). Compaction carries detected discontinuities forward; timestamps remain actual observation times. The checkpoint task writes the separate demo-equity-v1.json and binance-equity-v1.json with a version/source header, synced temporary file and atomic replacement; it checkpoints approximately every 30 seconds and drains on graceful shutdown. A forced termination can lose uncheckpointed samples, not committed trades. The sampler pauses during its own checkpoint and skips missed ticks, never delaying feed tasks. A failed checkpoint reports an error and retries; an invalid, corrupt or oversize history is preserved and not overwritten, with new observations held in memory until the user repairs/moves the history file and restarts. No inactive-source equity files are created solely by starting the other account.

The loopback GET /api/portfolio accepts explicit source and 1h/24h/7d/30d range. A bounded chart representation contains at most 1,600 points with gap markers carried across condensed groups, while the summary metrics use all retained fully marked observations within that range. Period return is last divided by first complete equity minus one, and sampled max drawdown uses the running observed peak; fewer than two complete samples yields no period metrics. Retention compaction, missed samples and stale marks can omit real peaks or troughs. CSV requests full retained points for that range, not a reconstructed tick-level series. The Portfolio page polls history only when opened and at most every ten seconds during ordinary state polling; current metrics continue to use the standard account snapshots. Late responses from old sources/ranges are discarded.

Validation (2027-01-01): Windows x64, stable Rust MSVC, locked dependencies and all desktop features. 38 Rust tests passed (2 opt-in benchmarks ignored), including sampled drawdown and return, incomplete marks, compaction bounds, extreme-return arithmetic, source-isolated persistence and checkpoint capture. The standalone build and executable loopback integration (observed marked portfolio and restart history), 21 JavaScript tests, and Chromium UI contract (range selection, CSV, source separation and responsive desktop/mobile layouts) passed. A follow-up verification included shared-engine source-change fencing. Live Binance sustained-load and target-PC latency remain unverified. Validation run: https://github.com/Macilvoy/trading-terminal/actions/runs/53080213619
