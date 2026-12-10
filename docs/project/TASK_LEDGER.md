# Task Ledger

Root adds a row when it delegates and updates it on completion. A retry gets a suffixed number (`3.2b`). "Done" means root re-verified the result, and the row records root's counts.

| # | Task | Env | Provider / model | Task / thread id (prefix) | Branch / output | Status |
|---|---|---|---|---|---|---|
| 0.1 | Preflight, bootstrap `docs/project/`, baseline (Rust 169 pass / 2 ignored; UI 240) | Windows | root | — | `main` | Done |
| ZR.0 | Production PKCE check (D-004) | Windows | root + owner | — | spike script | Done: confidential `rLac…` → invalid_client; public `_up3N…` + HTTPS redirect → exchange OK, no secret (D-013). Revoke returned HTTP 400: re-checking |
| ZRC | Independent review of CONTRACTS.md v1.0 | Windows (shared, read-only) | codex_ws5 / gpt-6.2-sol | `5cb46792` | report: 4 High, 7 Medium → v1.1 | Done |
