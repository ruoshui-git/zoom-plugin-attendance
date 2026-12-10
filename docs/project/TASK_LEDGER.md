# Task Ledger

Root adds a row when it delegates and updates it on completion. A retry gets a suffixed number (`3.2b`). "Done" means root re-verified the result, and the row records root's counts.

| # | Task | Env | Provider / model | Task / thread id (prefix) | Branch / output | Status |
|---|---|---|---|---|---|---|
| 0.1 | Preflight, bootstrap `docs/project/`, baseline (Rust 169 pass / 2 ignored; UI 240) | Windows | root | — | `main` | Done |
| ZR.0 | Production PKCE check (D-004) | Windows | root + owner | — | spike script | Waiting on owner |
