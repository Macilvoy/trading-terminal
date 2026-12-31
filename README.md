# Trading Terminal

A local-first Rust cryptocurrency trading research terminal. It combines interactive technical-analysis charts, public Binance Spot market data, simulated execution, and strategy research in one original interface.

**Milestone 0.1 — initial paper-trading and analytics foundation.** No real-money orders, account credentials, private endpoints, subscriptions, or hosted services. Binance public market data is the default; synthetic demo mode is an explicit offline/development option. All data and simulated balances remain on the local machine.

## Start on Windows

Requirements: Git, the stable Rust MSVC toolchain and Visual Studio C++ Build Tools (Desktop development with C++ / Windows SDK). No Node or Python is needed for the application.

Install Rust from [rustup.rs](https://rustup.rs/) if necessary. Open a new PowerShell window after installation and verify `cargo --version`.

```powershell
git clone https://github.com/Macilvoy/trading-terminal.git
cd trading-terminal
cargo run --release
```

Open **http://127.0.0.1:8765**. Press Ctrl+C in the terminal to stop. Alternatively, run `start-terminal.cmd` or `.\start-terminal.ps1` to build and open the browser automatically (if Windows allows running the local script). First build requires internet access to download Rust dependencies. Use the release build for timing measurements.

## How to use

1. The app starts in **Binance public** mode with real public Spot market data and a virtual 10,000 USDT paper account.
2. Pick BTC, ETH, SOL, BNB, or XRP against USDT, and select a timeframe. Zoom with the wheel; drag to pan. Enable SMA 20, EMA 50 and volume or switch to a line chart.
3. The default feed requests historical candles and listens to public spot depth, trades and kline WebSocket streams. No keys or account connection are needed. If the feed cannot connect, it retries and paper orders remain disabled; it never silently switches to demo. Select **Synthetic demo (offline)** only when intentionally testing with fictional prices.
4. Enter a base asset quantity and simulate a market buy or sell. The order uses the current opposite-side top-20 depth, sweeps levels, includes an assumed 10 bps fee, and rejects insufficient cash/assets, insufficient depth, stale quotes, or orders above 2,500 USDT. A snapshot may be consumed by at most one simulated order in each account. This is deliberately not an exchange matching engine.
5. Review portfolio positions, fill history, cash, fees and realized P&L. Demo and Binance-data paper accounts start with separate 10,000 synthetic USDT balances. The balances, trades and selection are session-only and reset on restarts. Positions outside the current market are marked at their last observed value.
6. Open **Research**, configure the SMA crossover periods, capital, fee and slippage, and run a backtest on the selected feed's loaded closed candles (up to 300). Signals use only the previous candle, fills use the next open, and remaining holdings are marked to market rather than forcibly sold. Results include net return, buy-and-hold comparison, drawdown, fees and trade counts.

## Project layout

- `src/market.rs`: bounded market state, synthetic generator, Binance public REST/WS feed, freshness and reconnect logic.
- `src/paper.rs`: decimal spot accounting and depth-based simulated fills.
- `src/research.rs`: deterministic closed-candle SMA replay.
- `src/main.rs`: local Axum HTTP API and embedded dashboard assets; bound to loopback only.
- `web/`: dependency-free original HTML/CSS/JS interface and Canvas chart.
- `tests/`: frontend contract checks.
- [Architecture](docs/ARCHITECTURE.md) | [Development roadmap](docs/ROADMAP.md).

## Validation

```powershell
cargo test
cargo test --release benchmark_partial_depth -- --ignored --nocapture
node --test tests/ui_logic.test.cjs
```

The optional benchmark reports synthetic one-level JSON parse + snapshot replacement p50/p95/p99; it is **not** a live market round-trip or full execution benchmark. A genuine live-event benchmark and UI-load isolation test are planned.

Optional browser acceptance uses Python 3 and Playwright only for development:

```powershell
python -m pip install playwright
python -m playwright install chromium
python tests/ui_contract.py
```

Set `CHROMIUM_PATH` to a compatible installed Chromium-based browser if preferred. The browser test uses a mocked API; it does not verify Rust or live Binance.

**Implementation validation:** eight dependency-free Node UI contract tests passed, including the default public feed, explicit demo switching, and disconnected-feed safety checks. Rust compiler/runtime and a full Chromium binary were not available in the authoring workspace, so Rust compilation, unit tests, end-to-end browser smoke and actual Binance connectivity remain unverified until run on a toolchain-equipped machine. Cargo.lock should be generated and committed from the first successful build. No automated GitHub Actions workflow or paid service is enabled.

## Limitations and safety

This release is research and simulated execution software, not a production or high-frequency trading system. The 100 ms partial depth snapshot is **not** a full synchronized exchange order book; order queue position, fills, latency/slippage in real markets, exchange precision and minimum-notional filters are not modeled. Fees and notional limits are simulator assumptions. Synthetic histories are independently generated on symbol/timeframe changes. Backtests use limited historical bars and are not out-of-sample evaluations. No results guarantee future profits.

There is no credential input, live trading switch, leverage, derivatives, or withdrawal functionality.

## Public exchange interface

Implementation sources: [Binance market-data-only endpoints](https://github.com/binance/binance-spot-api-docs/blob/master/faqs/market_data_only.md), [Spot WebSocket streams](https://github.com/binance/binance-spot-api-docs/blob/master/web-socket-streams.md), [Spot REST API](https://github.com/binance/binance-spot-api-docs/blob/master/rest-api.md).
