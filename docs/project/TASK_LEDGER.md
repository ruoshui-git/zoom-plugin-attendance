# Task Ledger

Root adds a row when it delegates and updates it on completion. A retry gets a suffixed number (`3.2b`). "Done" means root re-verified the result, and the row records root's counts.

| # | Task | Env | Provider / model | Task / thread id (prefix) | Branch / output | Status |
|---|---|---|---|---|---|---|
| 0.1 | Preflight, bootstrap `docs/project/`, baseline (Rust 169 pass / 2 ignored; UI 240) | Windows | root | — | `main` | Done |
| ZR.0 | Production PKCE check (D-004) | Windows | root + owner | — | spike script | Done: confidential `rLac…` → invalid_client; public `_up3N…` + HTTPS redirect → exchange OK, no secret (D-013); refresh OK. Open: revoke → 400 invalid_client (public client); returned `state` truncated to 5 chars on HTTPS redirect (runs 2–3; loopback sign-ins 2026-11-19..22 kept the full state). Run 4: sent `abcdefghijklmnopqrstuvwxyz012345`, got `abcde` → D-014 prefix matching; revoke → D-015 |
| ZRC | Independent review of CONTRACTS.md v1.0 | Windows (shared, read-only) | codex_ws5 / gpt-6.2-sol | `5cb46792` | report: 4 High, 7 Medium → v1.1 | Done |
| ZR.1 | Desktop orchestrator: ZR-2..ZR-5 (phase 0 zoom-auth, slice A cli, slice B launcher/MSIX) | Windows (worktree) | codex_ws1 / gpt-6.2-sol high | `87cd7d8e` | `integration/zr` | Running |
| ZR.2 | Website callback + connect pages (ZR-6, ZR-7) | zoom-tracker (shared + cd) | codex_ws2 / gpt-6.2-sol high | `f5d18ab8` | zoom-tracker `desktop-oauth-pages` (commit only) | Running |
| ZR.1A | Desktop and developer CLI OAuth receivers and configuration | Windows (worktree) | codex_ws3 / gpt-6.2-sol priority | `90608728` | `t3/zr-slice-a-applink` at `4323347` | Pushed and integrated. Root verification pending. |
| ZR.1B | Windows launcher link handoff and protocol registration | Windows (worktree) | codex_ws4 / gpt-6.2-sol priority | `fe51fbb1` | `t3/zr-launcher-link-protocol` at `ae37616` | Pushed and integrated. Root verification pending. |
