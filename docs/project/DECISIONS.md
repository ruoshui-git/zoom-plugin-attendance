# Decision Log

Each entry records the decision, the reason, the rejected alternatives and who approved it (owner or root). Supersede an entry with a new one instead of editing it.

## D-001: Orchestration topology (2026-12-10)
- **Topology:** Root (Claude) plans, verifies and merges. A milestone with parallel slices goes to a Codex Sol orchestrator, which runs worktree workers on `t3/*` branches and integrates on `integration/<milestone>`. Work in the sibling `zoom-tracker` repo (website) runs as a direct delegate with `isolation: "shared"` on a named branch, one at a time. Fresh delegates on a different account review independently.
- **Approved by:** owner.

## D-002: Sign-in relays the code through the website and an app link (2026-12-10)
- **Decision:** Zoom redirects to `https://www.attendflow.org/desktop/oauth/callback/`; the static page forwards `code`/`state` to the app with `attendflow-desktop://oauth/callback`. The app keeps PKCE + `state` and exchanges the code itself (public client, no secret).
- **Why:** Zoom requires FQDN redirect/allow-list entries and forbids loopback. A stolen code is useless without the app's PKCE verifier.
- **Rejected:** the page calling `127.0.0.1` itself (Chrome/Edge local-network permission prompt, still looks like loopback); copy/paste of the code (poor UX).
- **Approved by:** owner.

## D-003: New landing page `/desktop/connect/` (2026-12-10)
- **Decision:** Direct Landing URL becomes `/desktop/connect/` with a "Connect with Zoom" button (`attendflow-desktop://connect`) and install steps for people without the app. Authorization method stays "From your site".
- **Why:** the desktop app has no AttendFlow account; Zoom's own sign-in is the "log in first" step. "Install from Marketplace" would need a backend to complete a code without our PKCE verifier.
- **Rejected:** adding a connect section to `/desktop/`.
- **Approved by:** owner.

## D-004: Verify production PKCE before coding (2026-12-10)
- **Decision:** after the owner updates the Zoom console, root checks by hand that the production client ID accepts Authorization Code + PKCE with no secret and the HTTPS redirect, before delegating code.
- **Why:** Zoom's PKCE page now returns 404, and the production ID was never exercised.
- **Approved by:** owner.

## D-005: Loopback kept as a hidden local setting (2026-12-10)
- **Decision:** keep the loopback listener behind `loopback_redirect_uri` (config.toml / env), off by default, for development or if the website is unavailable.
- **Caveat:** it only works with a client ID whose Zoom allow list contains that loopback URL. The reviewed app must not list loopback (Zoom review note), so in practice this means a separate private development app.
- **Rejected:** removing loopback entirely (root's first recommendation).
- **Approved by:** owner.

## D-006: Production client ID corrected (2026-12-10)
- **Decision:** `rLac8pwZSfaYeAnIH28uDw` is the Production client ID (Zoom reviewer, 2026-12-10); `_up3N0AUTXmUr5u0F74umg` is Development. Earlier notes calling `rLac…` "confidential" were wrong; its 2026-11-18 "Invalid redirect" came from the loopback redirect.
- **Approved by:** root, from Zoom's review note.

## D-007: Link scheme and callback page shape (2026-12-10)
- **Decision:** scheme `attendflow-desktop`; one bilingual callback page (the redirect URI is a single URL); landing page has en + zh-cn variants like the rest of the site.
- **Approved by:** root.

## D-008: Zoom console settings for resubmission (2026-12-10)
- **Decision (owner action):** Development and Production tabs: OAuth redirect URL and PKCE redirect URL = §1 web redirect URI; OAuth allow list = that URL only (127.0.0.1 removed); Direct Landing URL = `/desktop/connect/`; "Use Public Client OAuth" on in Production.
- **Approved by:** owner (plan approval).

## D-009: App link scheme is `org.attendflow.desktop` (2026-12-10, supersedes the scheme in D-007)
- **Decision:** reverse-domain scheme with single-slash links (`org.attendflow.desktop:/connect`), per RFC 8252 §7.1.
- **Why:** review ZRC-06; it lowers the chance of another app claiming the same scheme. PKCE still protects a code that another handler intercepts.
- **Approved by:** root.

## D-010: Outside pages may trigger `connect` (2026-12-10)
- **Decision:** a `connect` link from any web page may open the app and start a Zoom sign-in. The browser's "open AttendFlow Desktop?" prompt is the user's confirmation, and the worst outcome is an unwanted Zoom consent tab. No caller authentication or user-scoped rendezvous for `/api/link`: a forged callback needs the attempt's `state`, and an intercepted code needs the PKCE verifier.
- **Why:** review ZRC-02. The landing page needs exactly this behaviour; extra IPC authentication adds complexity without protecting anything PKCE + state don't already cover.
- **Approved by:** root.

## D-011: One app per user session; only the bound owner receives links (2026-12-10)
- **Decision:** `app` confirms its own server bound `127.0.0.1:47812` before showing a window; otherwise it exits. Today's behaviour (a second window attached to the first instance's server) is dropped.
- **Why:** review ZRC-03; two cold `connect` activations must not produce two apps.
- **Approved by:** root.

## D-012: Remove the development client-secret path (2026-12-10)
- **Decision:** delete `ATTENDFLOW_CLIENT_SECRET` support; all token calls are public-client calls.
- **Why:** review ZRC-11; a stray environment variable must not change how a release build authenticates.
- **Approved by:** root.

## D-013: The app's client ID is the Production *public* client ID (2026-12-10, supersedes D-006)
- **Decision:** release builds keep `_up3N0AUTXmUr5u0F74umg`, which the Zoom console (Production tab, App credentials, "Public client ID") lists for Production. The Development public client ID is `Bx_BshuPT3u9Z5IQNZjSdQ`. `rLac8pwZSfaYeAnIH28uDw` is Production's confidential Client ID, which needs a secret.
- **Evidence:** D-004 check 2026-12-10: `rLac…` + PKCE + HTTPS redirect → authorize OK, token exchange `400 invalid_client`; `_up3N…` + PKCE + HTTPS redirect → exchange OK with no secret, scope `plugin_sdk:read:connection_meta`, refresh token issued. Owner screenshots of both console tabs.
- **Consequence:** Zoom's third review note is a misunderstanding (the reviewer compared against the confidential Client ID); the reply explains it. No client-ID code change.
- **Approved by:** root, from console evidence.

## D-014: Match the returned `state` by prefix (2026-12-10)
- **Decision:** accept a returned `state` of 5 or more characters that is a prefix of the attempt's state (contract §8).
- **Evidence:** D-004 runs 2–4: with the public client ID and the HTTPS redirect, Zoom returned only the first 5 characters (sent `abcdefghijklmnopqrstuvwxyz012345`, got `abcde`). With the confidential ID (run 1) and with loopback (app log, 2026-11-19..22) the full value came back.
- **Why acceptable:** PKCE already prevents code injection / login CSRF (RFC 9700 §2.1.1); a forged code fails at the token exchange. 5 random base64url characters still tell a stale tab from the current attempt.
- **Rejected:** dropping `state` (keeps the stale-tab check); exact matching (every sign-in would fail).
- **Approved by:** root.

## D-015: Sign-out can't revoke a public client's grant (2026-12-10)
- **Decision:** keep the best-effort revoke, but word the UI, docs and test plan as "signs out on this computer"; full removal is Zoom Marketplace > Manage > Added Apps (contract §8).
- **Evidence:** D-004 runs 3–4: `/oauth/revoke` with `token` + `client_id` → `400 invalid_client` ("Invalid client_id or client_secret").
- **Approved by:** root (owner may object).

## D-016: Upgrade rusqlite before the reviewer build (2026-12-10)
- **Decision:** after ZR merges, a separate task upgrades `rusqlite` 0.32 → 0.41+ (`libsqlite3-sys` ≥ 0.39, SQLite ≥ 3.54) to clear RUSTSEC-2026-0459, then the reviewer zip is built.
- **Correction (2026-12-10):** Dependabot #17 is not this advisory; it is GHSA-8wcq-xq25-7fhm in `cookie` < 0.18.3 (via `wry`), which only affects processes that `fork()` (never on Windows). `cookie` was bumped to 0.18.3 anyway so the alert list Zoom's reviewers see is clean. Done in ZR.6 (rusqlite 0.44) and the cookie bump.
- **Why:** the advisory needs a crafted database + `-wal` pair, and the app opens only its own `data.db`, so real risk is low; but Zoom's security review looks at open Dependabot alerts, and the fix is a dependency bump.
- **Approved by:** root (owner may object).

## D-017: A plain second start focuses the running app (2026-12-10)
- **Decision:** add the launcher-only link `org.attendflow.desktop:/focus` (contract v1.4). A start with no link argument first forwards it; if the running app answers 2xx, the launcher exits. Otherwise it starts the app as before.
- **Why:** since D-011 a second `app` exits when it can't bind 47812, so starting the app while it runs did nothing visible (before ZR it opened a second window). Found in the live test, 2026-12-10.
- **Rejected:** a named mutex or window search in the launcher (a second mechanism beside `/api/link`); letting the second `app` focus the first itself (it would need its own route to the running process anyway).
- **Cost:** none on a cold start: the launcher's loopback connect turns off SYN retransmission, so a refused probe returns at once (unit test asserts three refusals in under 1 s).
- **Approved by:** root.

## D-018: Roster groups get a code and a name (2026-12-12)
- **Decision:**
  - A group has a **Group code** (分组代码), which tables, filters, exports and profile rules use, and a **Group name** (分组名称), shown only in tooltips, pickers and the Groups tab.
  - Both are stored in a groups list.
  - Roster people keep storing the code in `group`, so the engine, records and exports don't change (contract §9).
- **Why:** owner wants a list of existing groups, dropdowns instead of free text, and a readable name without longer codes.
- **Rejected:**
  - "Group ID" (suggests a fixed system key users can't edit).
  - "Group + Description" (reads as long-form and optional).
  - A separate stable group id behind the code (extra indirection for no user-visible gain).
- **Approved by:** owner.

## D-019: Changing a code cascades to the roster and to exact profile entries, not to history (2026-12-12)
- **Decision:**
  - Roster people and exact (non-wildcard) profile entries follow a code change.
  - Wildcards are left alone; the confirm summary warns about any that stop matching.
  - Past records and the live session's profile snapshot keep the old code.
- **Rejected:** blocking renames of codes in use.
- **Approved by:** owner.

## D-020: The groups list is derived from the data by an idempotent "ensure groups" (2026-12-12)
- **Decision:**
  - Every code used by the roster or by an exact profile entry must exist in the groups list. Missing ones are added with an empty name, at startup and after every write that can add a code.
  - That is also the migration for existing users and for old backups.
- **Why:** one rule covers migration, imports, old backups and inline creation; nothing is renamed or lost.
- **Approved by:** root (owner approved "allow migration of old data").

## D-021: Code rules (2026-12-12)
- **Decision:**
  - Codes are 1–32 characters, trimmed and unique ignoring case. They may use any script.
  - Codes must not contain `*`, list separators (`,` `，` `、` `;` `；`), line breaks or control characters.
  - The Ungrouped spellings are reserved.
  - Names are 0–80 characters.
  - Legacy values that break the rules keep working and are flagged for renaming (contract §10).
- **Approved by:** owner ("strict-ish").

## D-022: Deleting a group ungroups its members (2026-12-12)
- **Decision:** after a confirm that shows the member count and the affected profiles, members become Ungrouped and exact profile entries for that code are removed.
- **Approved by:** root (part of the plan the owner approved).

## D-023: Group search matches code or name (2026-12-12)
- **Decision:** every search box or filter over groups matches either the code or the name, ignoring case.
- **Approved by:** owner (added 2026-12-12).

## D-024: Desktop history follows current config; AttendFlow history keeps stored rows (2026-12-12)
- **Decision:**
  - Desktop native records stay derived from events plus the current config, which is existing behavior for every roster or profile edit. So a code change or delete shows in past Desktop records, and the confirm summary says so.
  - AttendFlow's stored rows for ended records are never rewritten.
- **Why:** freezing per-record config snapshots on Desktop would be a redesign of record derivation (RGC-01) for little gain: after a rename, the group is the same group.
- **Rejected:** snapshotting the roster and profiles into each Desktop record before a cascade.
- **Approved by:** root. Reported to the owner because the plan said past records keep the old code.

## D-025: Deleting a group can't widen a profile's scope (2026-12-12)
- **Decision:** refuse a delete that would empty a profile's non-empty `includedSubgroups`, because an empty list means "all groups". The user edits the profile first (contract §14.4).
- **Rejected:** a warning plus confirm (RGC-04's proposal), because one click would silently change who counts as expected.
- **Approved by:** root (refines D-022).

## D-026: Ungrouped export token falls back to `__UNGROUPED__` on a legacy collision (2026-12-12)
- **Decision:** roster CSV export writes the localized `未分组` / `Ungrouped` for ungrouped people. If an exact legacy group with that code exists, it writes `__UNGROUPED__` instead (contract §15.4).
- **Why:** with that legacy code, the localized token would be ambiguous (RG1R-04). `__UNGROUPED__` can never be a group's identity.
- **Approved by:** root.
