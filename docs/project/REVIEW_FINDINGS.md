# Review Findings Register

Every finding is recorded with its severity, its disposition and the change that resolves it. "Accepted" means root checked the reasoning, not just that a reviewer said so. "Declined" must give a reason.

## Review ZRC: CONTRACTS.md v1.0 (`1a66306`)

**Reviewer:** codex_ws5 / gpt-6.2-sol, task `5cb46792`, 2026-12-10. **Verdict:** freeze with amendments.

| ID | Sev | Finding (short) | Disposition | Resolution |
|---|---|---|---|---|
| ZRC-01 | High | MSIX `uap:Protocol` has no `Parameters`; use `uap3` | Accepted | v1.1 §5 |
| ZRC-02 | High | Callers of `/api/link` and links are unauthenticated | Partly accepted: exact Host + Origin, JSON, no CORS. Declined: caller rendezvous (D-010; PKCE + state cover it) | v1.1 §7, D-010 |
| ZRC-03 | High | Listening port ≠ ready owner; cold-start races | Accepted | v1.1 §6–7, D-011 |
| ZRC-04 | High | Callback acceptance and token save need one attempt lifecycle | Accepted | v1.1 §8 |
| ZRC-05 | Medium | Loopback accepts a denial before checking state | Accepted | v1.1 §8 |
| ZRC-06 | Medium | Custom scheme collisions | Accepted: reverse-domain scheme | D-009, v1.1 §1–2 |
| ZRC-07 | Medium | Parsing and registry rules ambiguous | Accepted | v1.1 §2, §5 |
| ZRC-08 | Medium | Callback data in logs, errors, Hosting logs | Accepted; root checks Firebase Hosting request logging before deploy | v1.1 §3, §8. Checked 2026-12-10 via the Cloud Logging API (read-only): the project has no `firebasehosting.googleapis.com/webrequests` log (Hosting's Cloud Logging integration is off) and the www site has no rewrites (static, no Cloud Run), so callback query strings aren't stored in Google Cloud |
| ZRC-09 | Medium | Site layout's language redirect; auto-open fallback; headers | Accepted | v1.1 §3 |
| ZRC-10 | Medium | CLI registration, alternate ports, focus, messages | Accepted | v1.1 §6–7 |
| ZRC-11 | Medium | Config precedence; dev secret; effective ID check | Accepted | v1.1 §1, §8, D-012; root preflight `config show` on the ZIP |

## Review ZR1: integration/zr (`485021a`) + zoom-tracker desktop-oauth-pages (`df974ec`)

**Reviewer:** codex_ws5 / gpt-6.2-sol, task `c274c02f`, 2026-12-10. **Verdict:** merge with fixes.

| ID | Sev | Finding (short) | Disposition | Resolution |
|---|---|---|---|---|
| ZR1-01 | High | Landing page has no download button (zip/Store URLs empty) | Declined for now: linking the zip publicly before Marketplace approval conflicts with Zoom API terms §6.1 (publishing-status decision). Reviewers get the zip from the test plan; the page offers early access by email. Owner may decide otherwise | — |
| ZR1-02 | High | Auth lock held across ShellExecute | Accepted | ZR.4 |
| ZR1-03 | Medium | CLI `auth login` releases port before exchange/save | Accepted | ZR.4 |
| ZR1-04 | Medium | Loopback listener survives invalidation; success page before acceptance | Accepted | ZR.4 |
| ZR1-05 | Low | Expired waiting attempt swallows a retry until the timeout thread runs | Accepted | ZR.4 |
| ZR1-06 | Low | Loopback accepts before full request head | Accepted | ZR.4 |
| ZR1-07 | Low | Rust and website fixtures are separate | Declined: cross-repo shared fixtures add coupling; root's live end-to-end test (deployed page → app) covers the pair | — |
| ZR1-08 | Low | SETUP.md stale (loopback allow list, client secret) | Already fixed | `zr-docs@0685506` |

## Review ZR5: plain second start focuses the running app (`t3/zr-focus@8935df9`)

**Reviewer:** codex_ws3 / gpt-6.2-sol, task `568b3453`, 2026-12-10. Gates: 204 pass / 2 ignored, no clippy warnings on changed lines.

| ID | Sev | Finding (short) | Disposition | Resolution |
|---|---|---|---|---|
| ZR5-01 | Important | A cold `/focus` link spawned `app --link /focus`, which the app rejects: no window | Accepted | `ad7c475`: only `/connect` goes to `app --link` |
| ZR5-02 | Important | No tests at the entry points (launch argument, `/api/link` focus, developer receiver) | Accepted | `ad7c475`: three tests, allowed + denied |
| ZR5-03 | Nit | A listener sending 4xx headers then stalling delays a plain start by up to 5 s | Declined: needs an unexpected listener on 47812; the existing timeout bounds it | — |
| ZR5-04 | Nit | Pre-existing: two simultaneous first starts can race the legacy-folder rename and show "could not start" | Deferred: one-time migration, needs two launches within milliseconds on the first run after upgrade | — |

## Review ZR6: ZR.4 fixes (`485021a..19ce997`) + rusqlite 0.44 (`b054811`)

**Reviewer:** codex_ws5 / gpt-6.2-sol, task `aa3907f7`, 2026-12-10, at `f5fe03c`. Gates: 206 pass / 2 ignored. SQLite 3.55 opened 3.46-created databases unchanged (dump identical, WAL preserved). ZR1 verdicts: 02 partly, 03 fixed, 04 fixed, 05 fixed, 06 partly.

| ID | Sev | Finding (short) | Disposition | Resolution |
|---|---|---|---|---|
| ZR6-01 | Important | A failed browser reopen ends the waiting attempt, so the first Zoom tab gets `no_pending_sign_in`; a late first-launch failure can cancel after a reopen succeeded | Accepted (completes ZR1-02) | `85f8832`: reopen failure keeps the attempt; first-launch failure ends it only if no reopen showed the page; 2 tests |
| ZR6-02 | Nit | A failed first web launch leaves the timeout thread sleeping until the 5-min deadline | Deferred: bounded, needs repeated ShellExecute failures | — |
| ZR6-03 | Pre-existing | Developer `auth login`: a callback accepted just before the CLI deadline can get 200 while the CLI exits | Deferred: developer-only command, millisecond window; retry works | — |
| ZR6-04 | Pre-existing | Hidden loopback receiver accepts an HTTP/1.1 head with missing/duplicate `Host` (completes ZR1-06) | Deferred: loopback is a hidden developer setting bound to 127.0.0.1; a local process could already read the code | — |

## RGC: independent review of contract v2.0 (codex_ws5 / gpt-6.2-sol, task `f27da14b`, 2026-12-12)
| ID | Sev | Finding | Disposition |
|---|---|---|---|
| RGC-01 | High | Desktop derives records from current config; "history untouched" was unattainable as written | Contract §14.1, D-024 |
| RGC-02 | High | Trim identity, `__UNGROUPED__`, legacy `*`/case variants | §14.2 |
| RGC-03 | High | Stale confirmations; whole-list PUT bypass; atomicity | §14.3 |
| RGC-04 | High | Deleting the last included group widens scope to all | §14.4, D-025 (refuse) |
| RGC-05 | High | Backup/preset compatibility; preset UI drops unknown fields | §14.5 |
| RGC-06 | Medium | Dexie sync is CONFIG_SNAPSHOT; needs consistent read | §14.6 |
| RGC-07 | Medium | Pattern vs code syntax, separators | §14.7 |
| RGC-08 | Medium | CSV `，` rewrite, blank-group semantics, ambiguous match | §14.8 |
| RGC-09 | Medium | Missed surfaces; historical filter options | §14.9 |
| RGC-10 | Low | Example seed collisions | §14.10 |

## RG2R: independent review of zoom-tracker `599e5ab..381010d` (codex_ws5 / gpt-6.2-sol, task `f40b2886`, 2026-12-12)
| ID | Sev | Finding | Disposition |
|---|---|---|---|
| RG2R-01 | High | Stale roster/profile/bulk draft after a rename recreates the old code | Contract §15.3; fix in RG.2b |
| RG2R-02 | Medium | Roster CSV clear token overrides an exact legacy code `__ungrouped__` | §15.1; RG.2b |
| RG2R-03 | Medium | `，` regex rewrite breaks fullwidth files with `"`; export doesn't quote `，` | §15.5; RG.2b |
| RG2R-04 | Medium | Blank export cell can't restore an ungrouped person | §15.2/§15.4; RG.2b |
| RG2R-05 | Medium | Meeting DB bumps the Main-owned `configVersion` on ensure | RG.2b |
| RG2R-06 | Medium | Live filter manual reorder reset by attendance updates | RG.2b |
| RG2R-07 | Medium | Picker create race; no arrow-key navigation | RG.2b |
| RG2R-08 | Medium | Chip reorder keys and focus | RG.2b |
| RG2R-09 | Low | Rule tooltip missing on keyboard focus / `aria-describedby` | RG.2b |
| RG2R-10 | Medium | Missing component and version-policy tests | RG.2b |

## RG1R: independent review of Desktop `82f3545..bd96be8` (codex_ws5 / gpt-6.2-sol, task `bd8e1661`, 2026-12-12)
| ID | Sev | Finding | Disposition |
|---|---|---|---|
| RG1R-01 | High | Stale draft resends the old code after 409 or refresh | §15.3; fix in RG.1b |
| RG1R-02 | High | Clear token beats an exact legacy code in roster CSV | §15.1; RG.1b |
| RG1R-03 | Medium | Roster export blank for ungrouped people | §15.2; RG.1b |
| RG1R-04 | Medium | CONTRACT ISSUE: localized clear token collides with a legacy code | §15.4, D-026 |
| RG1R-05 | Medium | Export doesn't quote `，` (pre-existing) | §15.5; RG.1b |
| RG1R-06 | Medium | Groups CSV preview hides impact when local config is stale | RG.1b |
| RG1R-07 | Medium | Picker create race | RG.1b |
| RG1R-08 | Low | Picker arrow navigation | RG.1b |
| RG1R-09 | Low | Chip reorder keys and focus | RG.1b |
| RG1R-10 | Medium | Live filter reorder reset on row membership change | RG.1b |
| RG1R-11 | Medium | No cross-window config refresh after a cascade | RG.1b |

## RGF: re-review of both fix rounds (Desktop `bd96be8..1a5788b`, zoom-tracker `381010d..00e1758` + docs `d4787f5`; codex_ws5 / gpt-6.2-sol, task `e9ee2a6b`, 2026-12-12)
Prior findings: RG1R-02..10 Fixed, RG1R-01 and RG1R-11 Partial; RG2R-01..05 and -07..09 Fixed, RG2R-06 and RG2R-10 Partial.
| ID | Sev | Finding | Disposition |
|---|---|---|---|
| RGF-01 | High | Desktop profile rebase discards a chip removal or reorder during a concurrent rename | RG.1c |
| RGF-02 | High | Desktop roster draft applies to a replacement person after the ID is reused | RG.1c |
| RGF-03 | Medium | Desktop config refresh publishes a stale snapshot after awaiting records | RG.1c |
| RGF-04 | Medium | Desktop duplicate, uncoalesced refreshes re-read all records | RG.1c |
| RGF-05 | Medium | Desktop event missed in the startup gap or after a reconnect | RG.1c |
| RGF-06 | Medium | Desktop roster CSV mixes ASCII and fullwidth delimiters | RG.1c |
| RGF-07 | Medium | AttendFlow CSV parser lost tab/semicolon auto-detection (regression) | RG.2c |
| RGF-08 | Medium | AttendFlow live order reset when group membership changes | RG.2c |
| RGF-09 | Low | Docs: "all records recalculated" should be "current meeting" | RG.2c |
