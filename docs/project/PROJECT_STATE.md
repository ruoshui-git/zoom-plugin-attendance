# Project state

Updated 2026-12-10. Root keeps this current after every milestone, merge or handoff. It's the first file a replacement root reads.

## Current milestone
**ZR: Zoom Marketplace review fixes** (`REQUIREMENTS.md`, `CONTRACTS.md` v1.1, D-002..D-012).
Zoom denied the first submission on 2026-12-10 (landing URL, loopback redirect, development client ID).

Step 1 is the production PKCE check (D-004), which waits on the owner's Zoom console update (D-008).
After it passes: a Codex Sol orchestrator runs the desktop slices (ZR-1..ZR-5), and a direct worker builds the website pages in zoom-tracker (ZR-6, ZR-7).
Root writes ZR-8 and does ZR-9.

## Baseline on `main` (a6b9830)
- `cargo test --workspace`: 169 passed, 0 failed, 2 ignored.
- `apps/desktop-ui` `pnpm test`: 49 files, 240 tests passed.

## Open
- **Waiting on the owner:** Zoom console changes (D-008); one browser sign-in for the D-004 check (`spike-prod-pkce.ps1` in root's scratchpad: `start`, then `finish '<redirected URL>'`).
- **Unverified:** whether the production client ID accepts PKCE with no secret and an HTTPS redirect.
- **Known limitations:** loopback fallback (D-005) needs a client ID whose allow list includes loopback.

## Next
1. Run the D-004 check with the owner.
2. Delegate ZR desktop (orchestrator) and ZR website (worker) in parallel.
3. Root: ZR-8 docs and reviewer replies while they run.
