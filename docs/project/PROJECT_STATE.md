# Project state

Updated 2026-12-10. Root keeps this current after every milestone, merge or handoff. It's the first file a replacement root reads.

## Current milestone
**ZR: Zoom Marketplace review fixes** (`REQUIREMENTS.md`, `CONTRACTS.md` v1.4, D-002..D-017).
Zoom denied the first submission on 2026-12-10 (landing URL, loopback redirect, "development" client ID).

Code and docs are merged to `main` (`9b93de8`, pushed). The website half (callback + connect pages) is deployed from zoom-tracker `df974ec`.
Remaining: ZR-9 resubmission (owner) after the reviewer zip is published.

## Baseline on `main` (9b93de8)
- `cargo test --workspace --locked`: 208 passed, 0 failed, 2 ignored (real SDK).
- `apps/desktop-ui`: `pnpm check` 0 errors; `pnpm test` 50 files, 245 tests; `pnpm build` OK.
- Clippy: only pre-existing warnings in untouched code.

## Verified live (2026-12-10, packaged zip, real SDK, production public client ID `_up3N…`)
- In-app sign-in via HTTPS callback page → app link → `/api/link`; sign-out; landing-page connect (Edge open-app prompt → app, one window); legacy config migration; HKCU registration.
- Plain second start focuses the running window (ZR.5, at `8935df9`).

## Open
- **Unverified live:** "Connected to Zoom" with Zoom Workplace running (owner check); MSIX protocol activation; the `main` build opening the owner's real `data.db` with SQLite 3.55 (synthetic 3.46 databases pass, ZR6); cold `/focus` link after ZR5-01.
- **Waiting on the owner:** Firebase Cloud Logging answer (does the callback page's query string reach request logs?); resubmission with `docs/publishing/zoom-review-replies-2026-12.md`.
- **Deferred findings:** ZR5-03, ZR5-04, ZR6-02..04 (`REVIEW_FINDINGS.md`).
- **Known limitation:** the hidden loopback setting needs a client ID whose allow list includes loopback (the production app's doesn't).

## Next
1. Final live check of the `main` build (real DB, cold `/focus`), then `scripts/publish-download.ps1 -SkipBuild` (replaces the public reviewer zip and redeploys the website).
2. Update the owner's untracked `docs/publishing/review/*` (security policy, data retention, SAST/DAST test names, SSDLC, architecture diagram); owner re-exports PDFs.
3. Owner resubmits (ZR-9). Then remove the `zr-verify` worktree (branch `t3/zr-focus`, merged) once the owner's app runs from the published build.
