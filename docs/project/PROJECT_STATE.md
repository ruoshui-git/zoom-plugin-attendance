# Project state

Updated 2026-12-12. Root keeps this current after every milestone, merge or handoff. It's the first file a replacement root reads.

## Current milestone
**RG: roster group management** (both apps; `REQUIREMENTS.md` RG-1..RG-12, `CONTRACTS.md` v2.2 §9–§15, D-018..D-026). Done 2026-12-12: Desktop `integration/rg@e26cc0e` → `main`; zoom-tracker `roster-groups@428cd9e` → `main` + `production` (first CI deploy of the Zoom App); docs site deployed with main; reviewer zip republished. Reviews: RGC (contract), RG2R, RG1R, RGF; all findings fixed (REVIEW_FINDINGS). Not verified: live Zoom SDK / native WebView with the new UI, AttendFlow inside the Zoom client.

Baseline after RG (desktop): Rust 228 pass / 2 ignored; UI 293 tests / 56 files. zoom-tracker: 277 tests / 32 files.

Previous milestone:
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
- `main` build (`9b93de8`): cold `/focus` link starts the app plainly (no message); second start focuses; owner's real `data.db` opens with SQLite 3.55 (8 meetings, details load); "Connected to Zoom" with Zoom Workplace running (owner + `/api/zoom`).
- Firebase: no Hosting request log in Cloud Logging; www is static (ZRC-08).

## Open
- **Unverified live:** MSIX protocol activation (Store build, later).
- **Waiting on the owner:** resubmission with `docs/publishing/zoom-review-replies-2026-12.md`.
- **Deferred findings:** ZR5-03, ZR5-04, ZR6-02..04 (`REVIEW_FINDINGS.md`).
- **Known limitation:** the hidden loopback setting needs a client ID whose allow list includes loopback (the production app's doesn't).

## Next
1. Done 2026-12-10: reviewer zip from `9b93de8` published with `scripts/publish-download.ps1 -SkipBuild` (zoom-tracker deploy run 48642456809).
2. Done 2026-12-10 (ZR.7): owner's untracked `docs/publishing/review/*` updated; GitHub shows 0 open CodeQL / Dependabot / secret-scanning alerts. Owner re-exports PDFs (`export-pdfs.ps1`) and re-uploads the diagram PNG.
3. Owner resubmits (ZR-9). Then remove the `zr-verify` worktree (branch `t3/zr-focus`, merged) once the owner's app runs from the published build.
