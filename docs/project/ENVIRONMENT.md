# Environment and orchestration preflight

Recorded 2026-12-10 by root. Host-specific values (user paths, account names) belong in the git-ignored `ENVIRONMENT.local.md`.

## Host
| Item | Value |
|---|---|
| OS, RAM, free disk | Windows 11 Pro (26300), 16 GB RAM, ~166 GB free on C: (2026-12-10, after cleanup; a fresh worktree build needs ~2 GB) |
| Toolchains | Rust 1.100.0 (x86_64-pc-windows-msvc), MSVC, Node 24.14, pnpm 10.32 |
| Other workloads (must not disturb) | The owner's Zoom Workplace session and a running AttendFlow Desktop (`127.0.0.1:47812`). WSL is not used by this repo. |
| Reserved ports | 47811 (old loopback default), 47812 (app server). Workers use `8300 + 10 × n`. |
| Sibling repo | `../zoom-tracker`: website (www.attendflow.org, docs.attendflow.org). Pushing its `main` deploys www/docs; pushing `production` deploys the Zoom App (owner only). |

## T3 orchestration
- **Environments:** local Windows only.
- **Accounts and models** (confirmed with `orchestrator_capabilities` 2026-12-10): `codex`, `codex_personal`, `codex_ws1`..`codex_ws5`, each with `gpt-6.2-sol` and `gpt-6-luna`; always `serviceTier: "priority"`.
- `delegate_task` runs only in this repo's T3 project; zoom-tracker work uses `isolation: "shared"` + `cd ../zoom-tracker` on a named branch.

## Gates
| Gate | Command | Where |
|---|---|---|
| Rust tests | `cargo test --workspace` | repo root |
| Rust lint | `cargo clippy --workspace --all-targets` | repo root |
| UI | `pnpm install --frozen-lockfile; pnpm check; pnpm test; pnpm build` | `apps/desktop-ui` |
| Self-test | `cargo run -q -p attendflow-cli -- selftest` | repo root |
| Website | `pnpm --dir www build` (check its README for the exact script) | `../zoom-tracker` |
| Package | `.\scripts\package.ps1` (zip) / `-Msix` | repo root |
