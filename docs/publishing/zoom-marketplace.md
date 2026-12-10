# Zoom Marketplace submission: AttendFlow Desktop

Copy-ready text for every part of the Marketplace build flow and review. The
Marketplace app is the **General app** created for this project (not the AttendFlow
Zoom App). Fields marked **(you)** need a value only the owner has.

Sources checked 2026-11-18: [PKCE / public clients](https://developers.zoom.us/docs/integrations/pkce/),
[common rejection reasons](https://developers.zoom.us/docs/distribute/app-submission/common-rejection-issues/),
[SDK review requirements](https://developers.zoom.us/docs/distribute/sdk-feature-review-requirements/),
[app review process](https://developers.zoom.us/docs/distribute/app-review-process/),
[private and beta apps](https://developers.zoom.us/docs/distribute/sharing-private-and-beta-apps/).

---

## 1. Credentials and OAuth (Production tab)

| Setting | Value |
|---|---|
| App type | General app, **user-managed** |
| Use Public Client OAuth | **On**. The Production tab lists two IDs: the confidential **Client ID** `rLac8pwZSfaYeAnIH28uDw` (needs the secret; never used) and the **Public client ID** `_up3N0AUTXmUr5u0F74umg`, which the app uses (default in `scripts\package.ps1`). Development public client ID: `Bx_BshuPT3u9Z5IQNZjSdQ` |
| OAuth redirect URL | `https://www.attendflow.org/desktop/oauth/callback/` (Development and Production) |
| PKCE OAuth Redirect URL | `https://www.attendflow.org/desktop/oauth/callback/` (Development and Production) |
| OAuth allow list | `https://www.attendflow.org/desktop/oauth/callback/` only (no loopback: Zoom requires FQDNs) |
| Add the app | **From your site**; Direct Landing URL `https://www.attendflow.org/desktop/connect/` |
| Scopes | `plugin_sdk:read:connection_meta` (only this one) |
| Features > Access | Plugin SDK enabled (Windows) |
| Deauthorization | Zoom's standard removal (Option 1). No endpoint: the app has no server. See section 6 |

How sign-in works since the 2026-12-10 review (Zoom requires FQDN redirects and no loopback
entries): the app opens `zoom.us/oauth/authorize` with PKCE (S256) and `state`; Zoom redirects
to `https://www.attendflow.org/desktop/oauth/callback/`, a static page that passes `code` and
`state` to the installed app through the `org.attendflow.desktop:` link (Windows asks "Open
AttendFlow Desktop?"); the app checks `state` and exchanges the code with its PKCE verifier.
The page stores and sends nothing. Two Zoom behaviours, verified 2026-12-10 with the
Production public client ID: Zoom returns only the first 5 characters of `state` (the app
matches that prefix; PKCE is what stops code injection), and `/oauth/revoke` rejects public
clients, so sign-out deletes the local tokens and points to Added Apps for full removal.

A loopback redirect is still available as a hidden developer setting
(`loopback_redirect_uri`, see `docs/SETUP.md`); it only works with a separate private app
whose allow list contains the loopback URL. Never add loopback to this app.

### Why a public client ("Use Public Client OAuth" justification)

Short version for the form field:

> AttendFlow Desktop is a native Windows desktop app with no backend server, so it cannot
> keep a client secret confidential: anything shipped in the executable can be extracted.
> Following RFC 8252 (OAuth for native apps), it uses the public client ID with
> Authorization Code + PKCE (S256) and the system browser. Zoom redirects to
> https://www.attendflow.org/desktop/oauth/callback/, a static page on our domain that passes
> the authorization code and state to the installed app; the app verifies state and exchanges
> the code itself with its PKCE verifier, so an intercepted code is useless. Tokens are stored
> encrypted with Windows DPAPI for the current user and sent only to zoom.us. The only scope is
> plugin_sdk:read:connection_meta, used solely to authenticate the Zoom Plugin SDK connection to
> Zoom Workplace on the same computer.

Long version (if the review asks for detail):

> AttendFlow Desktop is a native Windows desktop application with no backend server.
> A client secret shipped inside a desktop executable cannot be kept confidential, so the
> app uses the public client ID with Authorization Code + PKCE (S256), as recommended
> for native apps by RFC 8252. Zoom redirects the browser to
> `https://www.attendflow.org/desktop/oauth/callback/`, a static page that forwards the
> code and `state` to the installed app through its registered `org.attendflow.desktop:`
> link; it stores nothing and makes no network requests. The app verifies `state` and
> redeems the code with its PKCE verifier, so a code intercepted on the way is useless
> to anyone else. Tokens are stored on the
> user's computer encrypted with Windows DPAPI (current user scope) and are only sent
> to zoom.us. The token is used for a single purpose: authenticating the Zoom Plugin SDK
> connection to the Zoom Workplace client on the same computer.

### Scope justification

> **plugin_sdk:read:connection_meta**: required by the Zoom Plugin SDK. The app passes
> the user's access token to `StartToolSuiteAuth`, which lets Zoom Workplace verify that
> the user signed in to AttendFlow Desktop is the same user signed in to the Zoom client
> before it opens the local IPC connection. Through that connection the app reads the
> in-meeting participant list, join/leave events, each participant's camera/microphone
> state, raised hands, emoji reactions and nonverbal feedback to record attendance. When
> the user clicks "Capture proof" (experimental), it also switches the user's own meeting
> view to gallery and pages through it with the SDK's view functions, then restores the
> view. It calls no Zoom REST APIs and requests no other scopes.
>
> **How to test:** sign in with Zoom from the app, then join a meeting in Zoom Workplace
> with the same account; the Live page lists participants within a few seconds.

---

## 2. Listing

| Field | Value |
|---|---|
| App name | AttendFlow Desktop |
| Short description (max 150) | Record Zoom meeting attendance on your own Windows PC, even as a participant. Roster matching, CSV/JSON export, data stays local. *(129 chars)* |
| Category | Productivity (secondary: Education, if offered) |
| Developer / company name | **(you)** |
| Contact email | support@attendflow.org |
| Landing / "Add" page | **From your site**: https://www.attendflow.org/desktop/connect/ ("Connect with Zoom" opens the app and starts the Zoom sign-in; install steps for people without the app) |
| Documentation URL | https://docs.attendflow.org/desktop/install-use-remove/ |
| Privacy policy URL | https://www.attendflow.org/privacy#desktop |
| Terms of use URL | https://www.attendflow.org/terms |
| Support URL | https://www.attendflow.org/support |
| Logo | `packaging/assets/icon-source.png` (resize to the size the form asks for) |

All URLs are on attendflow.org, which you own (Zoom rejects documents hosted on Google
Drive, Dropbox, etc.).

### Long description

> AttendFlow Desktop records attendance for the Zoom meetings you attend, right on your
> Windows computer, even when you are not the host or co-host.
>
> It runs next to the Zoom app (Zoom Workplace). Sign in with Zoom once; from then on,
> whenever you are in a meeting, AttendFlow Desktop records who joined, when they left
> and when they came back, using the same participant list the Zoom app already shows you.
>
> **Features**
> - Live attendance: present, left and returned participants with join and leave times.
> - Works as a participant: no host or co-host role needed.
> - Roster mode: import a roster (CSV) and see who is missing; match Zoom display names to
>   roster names, with aliases remembered for next time.
> - Meeting profiles: late and return thresholds per class or team.
> - Records: one record per meeting, with entry/exit history, raise-hand captures and name changes.
> - Camera and microphone: minutes with camera on, unmute count and minutes, per person.
> - Reactions and nonverbal feedback per person, with a "Yes" tally for quick check-ins.
> - Compact always-on-top window next to Zoom.
> - Proof screenshots (experimental): on your click, screenshots of your own Zoom meeting
>   window, saved with the participant list. They stay on your computer.
> - Import from the AttendFlow Zoom App (backups, presets, records).
> - Export to CSV or JSON. English and Simplified Chinese.
>
> **Privacy by design**
> AttendFlow Desktop has no server and no AttendFlow account. Attendance data, rosters and
> settings are stored only on your computer. The app requests a single Zoom permission,
> which lets it connect to the Zoom app on the same computer; it cannot read your meetings,
> recordings or contacts through the Zoom website.
>
> **Requirements:** Windows 10 or 11 (64-bit), Zoom Workplace for Windows 7.0.2 or later,
> signed in with the same Zoom account you use for AttendFlow Desktop.
>
> Please make sure meeting participants are informed that attendance is recorded (and that
> screenshots may be taken, if you use proof screenshots), as required by your organization
> and local law.

### Gallery (1200 x 780 px)

Ready in `docs/publishing/gallery/` (fictional class data; how to regenerate: its README):

1. `gallery-1-live.png`: "Attendance that takes itself" (Live page, roster mode).
2. `gallery-2-records.png`: "Every class becomes a record" (Records list).
3. `gallery-3-reactions.png`: "Quick check-ins with Zoom reactions" (record detail).
4. `gallery-4-aliases.png`: "Zoom names matched to your roster" (Name Matching).

Upload them in this order. The `@2x` copies (2400 x 1560) are for the Microsoft Store listing.

---

## 3. Technical design and security (build flow > Technical Design / security questions)

**Architecture.** A single Windows process (`attendflow-cli.exe`, Rust) plus a launcher.
It loads Zoom's official Plugin SDK (`zToolSuiteIPCProxy.dll`, Authenticode-signed by
Zoom) and connects over local IPC to the Zoom Workplace client on the same computer. A
local HTTP/WebSocket server bound to `127.0.0.1` serves the bundled UI to an embedded
WebView2 window. There is no backend, database server or cloud component.

**Data flow.** Zoom Workplace -> Plugin SDK IPC -> attendance engine -> local SQLite
database (`%LOCALAPPDATA%\AttendFlowDesktop\data.db`) -> UI on 127.0.0.1. The only outbound
network traffic is to `https://zoom.us/oauth/{authorize,token,revoke}`; during sign-in the
browser also loads the static callback page on www.attendflow.org, which stores nothing.

**Data collected.** Meeting number and topic; participants' display names, Zoom user
IDs, host/co-host/waiting-room flags, raised hands, join/leave timestamps, camera on/off
and microphone mute state and audio type, emoji reactions and nonverbal feedback; proof
screenshots the user captures on demand (images of the user's own Zoom meeting window,
which can show participants' video) with the participant list at that moment;
user-entered rosters, aliases and settings; local diagnostic logs. None of it is transmitted to the
developer or third parties.

**Use of Zoom data.** Only to compute and display attendance for the signed-in user's
meetings, on the user's computer. No analytics, no advertising, no AI training, no sale.

**Token handling.** Authorization Code + PKCE (S256) with `state` validation; HTTPS redirect
to a static page on www.attendflow.org that hands the code to the app through its registered
`org.attendflow.desktop:` link (the app accepts it only for its one pending sign-in, for 5
minutes, once); tokens encrypted at rest with Windows DPAPI (`CryptProtectData`, current-user
scope, app-specific entropy); in-memory copies zeroed after use; never logged (nor the
code or `state`). Refresh tokens are rotated and re-persisted. Sign-out deletes the token
file and attempts `POST /oauth/revoke` (Zoom rejects revocation by public clients, so the app
points users to Marketplace > Manage > Added Apps to remove access).

**Encryption in transit.** All calls to zoom.us use HTTPS (rustls, TLS 1.2+). Local IPC
is handled by Zoom's SDK. The local UI server listens on the loopback interface only.

**Local server hardening.** Binds 127.0.0.1 only; rejects foreign `Origin` headers
(CSRF) and foreign `Host` headers (DNS rebinding); state-changing account endpoints
require the app's own Origin; one instance per user (second instance cannot bind).

**Encryption at rest.** Tokens: DPAPI. Attendance database and proof screenshots
(`%LOCALAPPDATA%\AttendFlowDesktop\captures`): protected by the Windows user
profile's file permissions (and BitLocker if the user enables it); not separately encrypted.

**Retention and deletion.** Data stays until the user deletes it (deleting a record also deletes its
screenshots and its local event log; Settings > Clear Local Data deletes all records with their
screenshots and logs, rosters, aliases and profiles, keeping only app settings such as language;
uninstall + delete folder). Sign out revokes the grant. Documented at
https://docs.attendflow.org/desktop/install-use-remove/.

**Third parties / subprocessors.** None for the desktop app. (Microsoft Store distributes
the installer, if used.)

**Secure development.** Rust (memory-safe) with a thin C++ adapter around the SDK; unit
and integration tests (engine parity suite, API tests, UI tests); dependency lockfiles;
no secrets in the repository. Before submission, run and keep the reports from:
`cargo audit` (or `cargo deny check advisories`), `cargo clippy --workspace`,
`pnpm audit` in `apps/desktop-ui`.

**Vulnerability reporting.** security reports to support@attendflow.org.

### Technical Design form fields

**Technology stack** (paste):

> AttendFlow Desktop is a native Windows 10/11 (x64) desktop application with no backend
> server.
> - Languages: Rust (application), C (thin adapter around the Zoom SDK), TypeScript and
>   Svelte (user interface).
> - Zoom: Zoom Plugin SDK for Windows (zToolSuiteIPCProxy.dll, unmodified, from Zoom).
>   It authenticates with StartToolSuiteAuth and reads the in-meeting participant list and
>   join/leave events from Zoom Workplace over local IPC.
> - Zoom OAuth 2.0: /oauth/authorize, /oauth/token and /oauth/revoke, using Authorization
>   Code + PKCE (S256) as a public client. Only scope: plugin_sdk:read:connection_meta.
>   No Zoom REST APIs, webhooks or Zoom Apps SDK.
> - Windows APIs: DPAPI (CryptProtectData) for token encryption, Microsoft Edge WebView2
>   for the app window, ShellExecute to open the system browser for sign-in, a per-user
>   URL protocol registration (org.attendflow.desktop) to receive the sign-in result, Windows
>   Graphics Capture (Direct3D 11) to screenshot the user's own Zoom meeting window only when
>   the user clicks "Capture proof" (experimental; images stay on the computer).
> - Rust libraries: tokio and axum (local HTTP/WebSocket server bound to 127.0.0.1),
>   ureq with rustls (HTTPS/TLS 1.2+ to zoom.us), rusqlite with bundled SQLite (local
>   storage), wry/tao (WebView2 window), serde, sha2/base64/getrandom (PKCE), url, chrono,
>   clap, log, windows-sys.
> - UI libraries: Svelte 5, Luxon; built with Vite.
> - Storage: a local SQLite file and a DPAPI-encrypted token file in the user's profile.
>   No cloud storage or databases.
> - Build and distribution: Cargo, pnpm, MSVC; MSIX package through the Microsoft Store.
> - Security tooling: GitHub CodeQL (Rust, C/C++, JavaScript/TypeScript), Dependabot,
>   secret scanning with push protection.

**Architecture diagram:** upload `docs/publishing/review/architecture-diagram.png`
(source: `architecture-diagram.html`; re-render with Edge headless if it changes).

**Application development:**

| Question | Answer | Upload |
|---|---|---|
| Secure software development process (SSDLC)? | **Yes** | `review/pdf/ssdlc.pdf` |
| SAST and/or DAST? | **Yes** (SAST: CodeQL; the report says plainly that there is no hosted DAST because the app exposes no network service) | `review/pdf/sast-dast-evidence.pdf` |
| Periodic third-party penetration testing? | **No** | none |

**Additional documents:**

| Item | File |
|---|---|
| Vulnerability management policy | `review/pdf/vulnerability-management-policy.pdf` |
| Security policy | `review/pdf/security-policy.pdf` |
| Privacy policy | print https://www.attendflow.org/privacy to PDF after the next **Deploy public sites** run (it has the `#desktop` section) |
| Data retention/protection policy | `review/pdf/data-retention-and-protection-policy.pdf` |
| Incident management and response policy | `review/pdf/incident-response-policy.pdf` |
| Infrastructure/dependency management policy | `review/pdf/infrastructure-and-dependency-management-policy.pdf` |
| SOC2, ISO 27001 | leave empty (none) |

Re-generate the PDFs after editing the Markdown sources:
`.\docs\publishing\review\export-pdfs.ps1` (needs pandoc and Edge). Update the numbers
in `sast-dast-evidence.md` from the GitHub Security tab first.

---

## 4. Test plan (paste into "Test plan"; required on every submission)

The field allows 2000 characters; the text below is about 1730. Paste it as is (plain text).

```text
App type: native Windows desktop app using the Zoom Plugin SDK. There is no AttendFlow account; use your own Zoom account. No test credentials are needed.

Prerequisites: Windows 10/11 x64; Zoom Workplace for Windows 7.0.2+ signed in with your Zoom account; a second participant (another device or the Zoom web client).

Install
1. Download https://www.attendflow.org/downloads/AttendFlowDesktop-0.1.0-x64.zip (not yet code-signed: if SmartScreen appears, click More info > Run anyway).
2. Extract it and run AttendFlowDesktop.exe (no install or admin rights).

TC1 Authorization
1. Click "Sign in with Zoom" in the app (or "Connect with Zoom" on https://www.attendflow.org/desktop/connect/).
2. Sign in with the Zoom Workplace account and click Allow.
3. The browser opens our callback page and asks to open AttendFlow Desktop: allow it.
4. Expected: status (bottom left) shows "Connected to Zoom".

TC2 Attendance
1. Start a meeting in Zoom Workplace; join from the second device as "Test Guest".
2. Expected: the Live page lists both participants with join times.
3. The guest leaves. Expected: shown as left, with a leave time.
4. End the meeting. Records lists it; open it and click Export to save a CSV.

TC3 Account mismatch (optional)
Sign Zoom Workplace in with another account. Expected: the app shows "Different Zoom accounts" or "The Zoom app did not respond", with guidance.

TC4 Sign-out and removal
1. Settings > Sign out of Zoom > confirm. Expected: status "Not signed in"; tokens deleted.
2. Remove the app in Marketplace > Manage > Added Apps. Expected: if it runs, it asks you to sign in again.
3. Uninstall: delete the extracted folder. Data handling: https://docs.attendflow.org/desktop/install-use-remove/
```

Optional but recommended: a 3-5 minute demo video following TC1-TC4 (Zoom calls it
"highly helpful"). Upload it unlisted (e.g. YouTube) and link it in the test plan.

---

## 5. Requirements Zoom checks that are already handled in the app

| Requirement | Where |
|---|---|
| Production client ID in the build | `package.ps1 -ClientId` (baked in; `config show` prints it) |
| Least privilege scopes | one scope |
| User documentation: add, use, remove, data after removal | docs.attendflow.org/desktop/install-use-remove |
| Support URL with response expectations | attendflow.org/support (same wording as AttendFlow's accepted listing) |
| Deauthorization | Option 1 (Zoom standard removal); in-app sign-out deletes tokens and links to Added Apps |
| Policies on own domain | attendflow.org |

## 6. Deauthorization note (paste if asked)

> AttendFlow Desktop has no server and stores no Zoom data off the user's computer, so
> there is no server-side data to delete on deauthorization; we use Zoom's standard
> removal process. In the app, Settings > Sign out of Zoom deletes the locally stored
> tokens and points to Marketplace > Manage > Added Apps (Zoom's revoke endpoint does not
> accept public clients). If the user removes the app from the Marketplace
> instead, the app detects the revoked grant on its next connection attempt (refresh is
> rejected), deletes the local tokens and asks the user to sign in again. Local attendance
> records remain under the user's control and can be deleted in the app or by removing the
> app's data folder, as documented.
