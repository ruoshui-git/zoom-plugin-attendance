# Contracts (frozen)

**v1.0, 2026-12-10, milestone ZR.** Change only through a root-approved amendment plus a
decision in `DECISIONS.md`. Workers who find a gap stop and report a `CONTRACT ISSUE`.

## §1 Identifiers
| Name | Value |
|---|---|
| Web redirect URI (Zoom Development **and** Production) | `https://www.attendflow.org/desktop/oauth/callback/` (exact, with the trailing slash) |
| Production client ID (release default) | `rLac8pwZSfaYeAnIH28uDw` |
| Development client ID (dev builds via `-ClientId`) | `_up3N0AUTXmUr5u0F74umg` |
| App link scheme | `attendflow-desktop` |
| Landing page (Direct Landing URL) | `https://www.attendflow.org/desktop/connect/` (zh: `/zh-cn/desktop/connect/`) |
| App local server | `http://127.0.0.1:47812` (unchanged) |

Client IDs are public identifiers. There is still no client secret anywhere.

## §2 App links
- `attendflow-desktop://oauth/callback?<params>`: `<params>` is a subset of `code`, `state`,
  `error`, `error_description`, URL-encoded. Valid only with `state` and exactly one of
  `code` or `error`.
- `attendflow-desktop://connect`: no parameters (extra ones are ignored).
- Parsing: the scheme is case-insensitive; the URL host is the action (`oauth` with path
  `/callback`, or `connect` with path empty or `/`); anything else is `bad_link`. Links
  longer than 4096 bytes are `bad_link`. Unknown query parameters are ignored.
- One parser in Rust (`zoom-auth`), with tests, used by the app server and the CLI. The
  launcher may do a lighter check (scheme + action) for its not-running fallback.

## §3 Website callback page `/desktop/oauth/callback/`
- One page for both languages: text picked by `navigator.language.startsWith('zh')`.
- If the query has `state` plus `code` or `error`: build
  `attendflow-desktop://oauth/callback?` from **only** the §2 parameters present, call
  `history.replaceState(null, '', location.pathname)`, then navigate once to the link
  (`location.href = link`). Show an "Open AttendFlow Desktop" button with the same href,
  and short help: allow the browser's prompt to open the app; if nothing happens, make
  sure AttendFlow Desktop is running and click "Sign in with Zoom" again. With `error`,
  say the sign-in was cancelled or failed (still forward, so the app stops waiting).
- With no such parameters: explain that the page is part of AttendFlow Desktop sign-in,
  and link to `/desktop/connect/`.
- No third-party scripts, no analytics, no network requests from the page.
- Hosting headers for `/desktop/oauth/**`: `Cache-Control: no-store`,
  `Referrer-Policy: no-referrer`, `X-Robots-Tag: noindex`. The page must be served at the
  exact URI in §1 with HTTP 200 (no redirect, so the query is never dropped).

## §4 Landing page `/desktop/connect/` (en + zh-cn)
- Says AttendFlow Desktop has no AttendFlow account: connecting means signing in with Zoom
  from the app; Zoom asks you to sign in first if you aren't.
- Primary button "Connect with Zoom" → `attendflow-desktop://connect`.
- "Don't have AttendFlow Desktop yet?": the same download link and install steps as
  `/desktop/`, then "come back and click Connect with Zoom".
- Links: user guide (install-use-remove), privacy, support. Follows the site's design.

## §5 Link registration
- **Unpackaged (zip):** on every start the launcher makes sure
  `HKCU\Software\Classes\attendflow-desktop` has `(Default)` = `URL:AttendFlow Desktop`,
  `URL Protocol` = `""`, `DefaultIcon` = `"<launcher path>",0`, and
  `shell\open\command (Default)` = `"<launcher full path>" "%1"`. It writes only values
  that differ. A failure is logged, never fatal.
- **Packaged (MSIX,** detected with `GetCurrentPackageFullName`**):** no registry writes.
  The manifest declares `uap:Extension Category="windows.protocol"` with
  `uap:Protocol Name="attendflow-desktop" Parameters="&quot;%1&quot;"`.

## §6 Launcher with a link argument
When `argv[1]` starts with `attendflow-desktop:` (case-insensitive), the launcher never
opens a second window:
1. `POST http://127.0.0.1:47812/api/link`, headers `Origin: http://127.0.0.1:47812` and
   `Content-Type: application/json`, body `{"url":"<argv[1]>"}`, timeout 5 s.
2. 2xx: exit silently.
3. 4xx with a §7 error: show a message box (English line, then Chinese line) for
   `no_pending_sign_in` / `state_mismatch` ("AttendFlow Desktop isn't waiting for this
   Zoom sign-in. Click Sign in with Zoom in the app and try again.") and `bad_link`
   ("This AttendFlow Desktop link isn't valid.").
4. Connection refused or timeout (nothing listening): for `connect`, start the app as
   usual with `attendflow-cli.exe app --link <url>` (the app handles the link once its
   server is up, as in §7); for `oauth/callback`, show the `no_pending_sign_in` message.

## §7 `POST /api/link`
- Origin must equal `http://127.0.0.1:47812`, else 403. Body JSON `{"url": string}`, at
  most 8 KiB, else 400 `bad_link`.
- `connect` → 200 `{"ok":true,"action":"connect"}`: bring the window to the front; if not
  signed in, start sign-in exactly like the "Sign in with Zoom" button (re-open the
  pending authorize URL if one is pending). If signed in, only focus.
- `oauth/callback` → match `state` against the pending web sign-in:
  - match + `code` → 200 `{"ok":true,"action":"oauth_callback"}`; the code is exchanged
    in the background; progress is reported through the existing `zoom_status` messages.
  - match + `error` → 200 (same body); the sign-in ends with reason `sign_in_denied`.
  - no pending web sign-in, or its code was already delivered → 409 `{"error":"no_pending_sign_in"}`.
  - state differs → 409 `{"error":"state_mismatch"}`; the pending sign-in keeps waiting.
  - The window is brought to the front in every 200 case.
- Invalid link → 400 `{"error":"bad_link"}`.
- **Developer `auth login`** (web mode) binds `127.0.0.1:47812` for the duration of the
  sign-in and answers the same `POST /api/link` for `oauth/callback` only (other links →
  400 `bad_link`). If the port is taken it exits with "AttendFlow Desktop is running: sign
  in from the app".
- Logging: never log `code`, `state`, the verifier or tokens; log a link as its action only.

## §8 Redirect modes and configuration
- `Config.redirect_uri` defaults to the §1 web redirect URI; it must be `https://`.
  `ATTENDFLOW_REDIRECT_URI` still overrides it.
- A `redirect_uri` loaded from an existing `config.toml` that is a loopback URL (the old
  default) is replaced in memory by the web default, with one warning in the log.
- **Hidden loopback setting (D-005):** `loopback_redirect_uri` in `config.toml` (default
  empty) or `ATTENDFLOW_LOOPBACK_REDIRECT_URI`. When non-empty, sign-in uses the existing
  loopback listener (fresh ephemeral port, unchanged behaviour) with that URI, and
  `/api/link` callbacks are refused with `no_pending_sign_in`. `config init` gets
  `--loopback-redirect <url>`; `config show` prints the active mode.
- Pending web sign-ins expire after 300 s (reason `sign_in_timeout`), as today.
- `app.log` keeps printing `client_id`, mode and redirect URI per sign-in.
