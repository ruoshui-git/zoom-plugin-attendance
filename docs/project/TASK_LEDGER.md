# Task Ledger

Root adds a row when it delegates and updates it on completion. A retry gets a suffixed number (`3.2b`). "Done" means root re-verified the result, and the row records root's counts.

| # | Task | Env | Provider / model | Task / thread id (prefix) | Branch / output | Status |
|---|---|---|---|---|---|---|
| 0.1 | Preflight, bootstrap `docs/project/`, baseline (Rust 169 pass / 2 ignored; UI 240) | Windows | root | — | `main` | Done |
| ZR.0 | Production PKCE check (D-004) | Windows | root + owner | — | spike script | Done: confidential `rLac…` → invalid_client; public `_up3N…` + HTTPS redirect → exchange OK, no secret (D-013); refresh OK. Open: revoke → 400 invalid_client (public client); returned `state` truncated to 5 chars on HTTPS redirect (runs 2–3; loopback sign-ins 2026-11-19..22 kept the full state). Run 4: sent `abcdefghijklmnopqrstuvwxyz012345`, got `abcde` → D-014 prefix matching; revoke → D-015 |
| ZRC | Independent review of CONTRACTS.md v1.0 | Windows (shared, read-only) | codex_ws5 / gpt-6.2-sol | `5cb46792` | report: 4 High, 7 Medium → v1.1 | Done |
| ZR.1 | Desktop orchestrator: ZR-2..ZR-5 (phase 0 zoom-auth, slice A cli, slice B launcher/MSIX) | Windows (worktree) | codex_ws1 / gpt-6.2-sol high | `87cd7d8e` | `integration/zr` | Reported 485021a (198 Rust / 245 UI per orchestrator; workers ws3 `90608728`, ws4 `fe51fbb1`). Root verifying |
| ZR.2 | Website callback + connect pages (ZR-6, ZR-7) | zoom-tracker (shared + cd) | codex_ws2 / gpt-6.2-sol high | `f5d18ab8` | zoom-tracker `desktop-oauth-pages` (commit only) | Done: root re-verified (www build, 237 tests, Edge render: callback ok/zh/dup/error, connect page) + root wording commit; unmerged, undeployed |
| ZR.3 | Docs + reviewer replies (ZR-8, desktop repo part) | Windows | root | — | `zr-docs@0685506` (unmerged) | In progress: remaining = zoom-tracker www/docs sign-out + privacy wording (after ZR.2), owner's untracked `docs/publishing/review/*` (after code lands) |
| ZR1 | Independent review of integration/zr 485021a + zoom-tracker desktop-oauth-pages df974ec | Windows (shared, read-only) | codex_ws5 / gpt-6.2-sol high | `c274c02f` | report | Done: 2 High, 2 Medium, 4 Low → REVIEW_FINDINGS |
| ZR.4 | Fix ZR1-02..06 | Windows (worktree) | codex_ws3 / gpt-6.2-sol high | `20da56b8` | `t3/zr1-fixes` from 485021a | Running |
