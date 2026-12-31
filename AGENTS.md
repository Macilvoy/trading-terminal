# Project instructions

- Keep development confined to this trading-terminal repository.
- Windows-first, local-first, no mandatory paid APIs or services. Avoid unrelated infrastructure.
- Rust for latency-critical data and execution; keep UI/research nonblocking. Profile before optimizing and distinguish internal from network latency.
- Use bounded state and deterministic offline fixtures; include tests and update architecture/roadmap with every substantive milestone.
- Preserve the original UI. Do not copy proprietary interfaces or require a TradingView subscription.
- Default to real public Binance market data with simulated execution; synthetic data is opt-in for offline testing only. Never silently fall back to synthetic data. Public data is not an exchange account connection. Never introduce real-money order execution, credential collection, withdrawals, leverage, or a private Binance endpoint without separate explicit user request and review.
- No committed API keys, account data, or secret logs. No automatic paid service provisioning. Do not add a running CI workflow without discussing impact on usage.
- For Windows validation use stable Rust MSVC and `cargo test`; benchmark with release builds. Report unavailable validation honestly.
