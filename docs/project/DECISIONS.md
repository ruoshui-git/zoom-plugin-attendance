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
