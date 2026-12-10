# AGENTS.md: rules for every agent working in this repository

AttendFlow Desktop is a Windows app (Rust + Svelte) that records Zoom meeting attendance
through the Zoom Plugin SDK. It has no backend: data stays on the user's computer. The
repository is **public** on GitHub.

## Sources of truth (read before changing anything)
1. `docs/project/REQUIREMENTS.md`: requirement IDs for the current milestone.
2. `docs/ARCHITECTURE.md`, plus `docs/project/CONTRACTS.md`. **CONTRACTS.md is frozen.** Never change it without root approval. If it's wrong or missing something, stop and report a `CONTRACT ISSUE`.
3. `docs/project/DECISIONS.md` (D-001…). Don't contradict a decision. If one seems wrong, stop and report.
4. `docs/project/ORCHESTRATION.md`: roles, branches, briefs and reports for orchestrators and workers.

If these are ambiguous for your task, **ask in your report instead of guessing**. Two agents guessing differently produce incompatible code.

## Publication rules
- Never commit secrets, `.env` files, keys or tokens. Zoom client IDs are public and may be committed; client secrets never.
- Never commit real personal data or host-specific values: user names, home-directory paths, meeting IDs, IPs, T3 environment and project IDs.
- Delegate task and thread IDs are fine to commit; keep them in the ledger for traceability.
- `docs/publishing/review/` and `docs/live-tests/2026-11-23/*.png` are the owner's untracked files: never stage them. Stage explicit paths, never `git add -A`.

## Stack and tooling
- Rust workspace (`crates/*`, MSVC toolchain, Windows only). UI: `apps/desktop-ui` (Svelte 5, Vite 6, Vitest 4, pnpm 10).
- Gates:
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets` (no new warnings in touched code)
  - `cd apps/desktop-ui; pnpm install --frozen-lockfile; pnpm check; pnpm test; pnpm build` (only when the UI is touched)
- A fresh worktree has no `target/`: the first `cargo test --workspace` builds ~2 GB and takes minutes. Run one cargo command at a time with a long timeout, and commit work in progress early.
- `vendor/` (Zoom SDK) is git-ignored; without it the bridge builds in stub mode, which is fine for auth/launcher work.
- Run `cargo fmt` only on files you changed, never across the workspace.
- Edit files with your patch tool, never with PowerShell string writes (they insert literal escapes).

## Environment
- Windows 11 host. The running app uses `127.0.0.1:47812`; don't start anything on 47811-47812 while the owner may be running the app. Tests bind ephemeral ports.
- Each worker that needs a server uses its own block, `8300 + 10 × n`, bound to 127.0.0.1. Stop every server you start.

## Git workflow
- Work on your own branch or worktree, never directly on `main`. Work only in your current working directory.
- Commit coherent, tested changes with clear messages, ending each with your agent attribution line.
- No force pushes or history rewrites. Local `t3/*` branches created before 2026-11-18 hold pre-scrub history: never push them.
- **Before reporting done:** gates pass for what you touched, your work is committed and your branch pushed.

## Quality bar
- Every state transition, policy and protected route has tests for both allowed **and** denied cases.
- Report honestly: what you ran, its pass/fail counts, what you did not verify, and open questions.
