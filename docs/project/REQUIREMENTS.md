# Requirements

## Milestone ZR: Zoom Marketplace review fixes (2026-12-10)

Zoom denied the first submission with three notes: the Direct Landing URL doesn't let users
integrate, loopback redirect/allow-list entries are not allowed (FQDN only), and the app
authorizes with Development credentials. Contract: `CONTRACTS.md` v1.3.

| ID | Requirement | Repo |
|---|---|---|
| ZR-1 | Release builds use the **Production public** client ID `_up3N0AUTXmUr5u0F74umg` (already the `package.ps1` default); docs name it correctly and the reviewer reply shows it is Production (D-013). | desktop |
| ZR-2 | Sign-in redirects to the HTTPS page `https://www.attendflow.org/desktop/oauth/callback/`; the page relays `code`/`state` to the app through the `org.attendflow.desktop:` link; the app keeps PKCE (S256) + `state` and exchanges the code with no client secret. | desktop |
| ZR-3 | The `org.attendflow.desktop:` link type is registered (zip: per-user registry by the launcher; MSIX: manifest). A link hands off to the running app without opening a second window. `connect` opens or focuses the app and starts sign-in. | desktop |
| ZR-4 | `POST /api/link` in the app, and the developer `auth login` command, accept the relayed callback per contract §7. | desktop |
| ZR-5 | Loopback redirect stays available as a hidden local setting (`loopback_redirect_uri`), off by default (D-005). | desktop |
| ZR-6 | Website callback page `/desktop/oauth/callback/` per contract §3 (bilingual, no analytics, no-store, no-referrer). | zoom-tracker |
| ZR-7 | Website landing page `/desktop/connect/` (en + zh-cn) per contract §4; becomes the Marketplace Direct Landing URL. | zoom-tracker |
| ZR-8 | Docs and submission material updated (zoom-marketplace.md, publishing README, test plan, tech design, architecture diagram, privacy/user docs, SETUP.md), plus replies to the three reviewer notes. | both |
| ZR-9 | www deployed; reviewer zip rebuilt with the production ID and published; production sign-in verified end to end. | root |

**Exit gate:** all gates pass on `main`; production sign-in works end to end from the
rebuilt zip against the deployed callback page; `connect` link works from the deployed
landing page; independent review findings dispositioned; owner has updated the Zoom
console (D-008) and has the reviewer replies.

## Milestone RG: roster group management (2026-12-12)

Both apps: AttendFlow (zoom-tracker) and AttendFlow Desktop. Contract: `CONTRACTS.md` v2.0 §9–§13.

| ID | Requirement | Repo |
|---|---|---|
| RG-1 | Groups list `{code, name}` stored per app (§9). Backups carry `rosterGroups`. Desktop imports it from AttendFlow backups. | both |
| RG-2 | Validation per §10, legacy-tolerant. | both |
| RG-3 | "Ensure groups" invariant and migration per §11. Existing data loses nothing. | both |
| RG-4 | Groups tab: list, member and profile counts, add, edit, code change with cascade, delete with cascade, CSV import/export, search (§12, §13). | both |
| RG-5 | Searchable group picker in roster add/edit and bulk edit, with inline create (§13). | both |
| RG-6 | Profile editor chip inputs for included subgroups and sort order, with reordering (§13). | both |
| RG-7 | Group-name tooltips wherever a code is shown (§13). | both |
| RG-8 | Group search and filters match code or name (D-023). | both |
| RG-9 | Example data per §13.1, both languages. | both |
| RG-10 | Tests for every rule, cascade and migration path, covering both allowed and denied cases. | both |
| RG-11 | User docs (www, both apps, en + zh) describe the Groups tab. | zoom-tracker |
| RG-12 | Ship: desktop main pushed and reviewer zip republished; zoom-tracker main and `production` pushed; www deployed. | root |
