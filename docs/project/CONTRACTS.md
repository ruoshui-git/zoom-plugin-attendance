# Contracts (frozen)

**v2.2, 2026-12-12, milestone RG:** v2.0 added §9–§13 (roster groups, D-018..D-023); v2.1 added §14 (amendments after review RGC, D-024, D-025); v2.2 adds §15 (after reviews RG2R and RG1R; items 4–5 added after RG1R, D-026). Later sections take precedence. §1–§8 are unchanged.

**v1.4, 2026-12-10, milestone ZR** (v1.1 = v1.0 amended after independent review ZRC, see
`REVIEW_FINDINGS.md`; v1.2 corrects the client IDs in §1, D-013; v1.3 adds `state` prefix
matching and sign-out wording in §8, D-014/D-015; v1.4 adds the `/focus` link for a plain
second start in §2, §6 and §7, D-017). Change only through a root-approved amendment plus a decision in
`DECISIONS.md`. Workers who find a gap stop and report a `CONTRACT ISSUE`.

## §1 Identifiers
| Name | Value |
|---|---|
| Web redirect URI (Zoom Development **and** Production) | `https://www.attendflow.org/desktop/oauth/callback/` (exact, with the trailing slash) |
| Production **public** client ID (release default, D-013) | `_up3N0AUTXmUr5u0F74umg` |
| Development **public** client ID (dev builds via `-ClientId`) | `Bx_BshuPT3u9Z5IQNZjSdQ` |
| Confidential client IDs (need a secret; never used by the app) | Production `rLac8pwZSfaYeAnIH28uDw` |
| App link scheme (D-009) | `org.attendflow.desktop` |
| Landing page (Direct Landing URL) | `https://www.attendflow.org/desktop/connect/` (zh: `/zh-cn/desktop/connect/`) |
| App local server and the only web-mode link receiver | `http://127.0.0.1:47812` |

Client IDs are public identifiers. There is no client secret anywhere: exchange, refresh
and revoke send `client_id` in the form body and never an `Authorization` header. The old
`ATTENDFLOW_CLIENT_SECRET` path is removed (D-012).

## §2 App links
Three links, single-slash form (RFC 8252 §7.1):
- `org.attendflow.desktop:/oauth/callback?<params>`
- `org.attendflow.desktop:/connect`
- `org.attendflow.desktop:/focus` (v1.4, D-017): sent only by the launcher itself on a
  plain start; the website never builds it.

One parser in Rust (`zoom-auth::applink`), with shared fixtures, used by the app server, the
CLI receiver and the launcher. The website builds links with the same rules. Rules:
1. Input is at most 4096 bytes and contains no ASCII control characters or spaces; else `bad_link`.
2. The scheme matches case-insensitively. The URL has no authority (`//`), userinfo, port
   or fragment; else `bad_link`.
3. The path is exactly `/oauth/callback`, `/connect` or `/focus` (case-sensitive); else
   `bad_link`.
4. The query is decoded once (`application/x-www-form-urlencoded`). Recognized keys:
   `code`, `state`, `error`, `error_description`. A recognized key appearing twice is
   `bad_link`. Unknown keys are ignored.
5. `/oauth/callback` needs a non-empty `state` and exactly one of a non-empty `code` or a
   non-empty `error`; else `bad_link`. `error_description` is optional and is never shown
   raw (see §7).
6. `/connect` and `/focus` ignore any query.

## §3 Website callback page `/desktop/oauth/callback/`
- A **standalone** HTML document built to `www/dist/desktop/oauth/callback/index.html`: it
  does not use the shared site layout, `lang-redirect.js` or any other script or resource
  from outside the page. One page for both languages, text picked by
  `navigator.language.startsWith('zh')`, both languages reachable.
- Its inline script runs first and, before anything else: reads `location.search`, then
  calls `history.replaceState(null, '', location.pathname)` (valid or not). The payload
  stays only in page memory.
- If the query is a valid callback per §2 (built from only the recognized parameters
  present), render the **"Open AttendFlow Desktop"** link with the app-link href first,
  then make one best-effort automatic attempt (`location.href = link`). Show help: allow
  the browser's prompt to open the app; if nothing happens, make sure AttendFlow Desktop
  is running (zip users: start `AttendFlowDesktop.exe` once so the link type is
  registered) and click "Sign in with Zoom" again. With `error`, say the sign-in was
  cancelled or failed (still offer the link so the app stops waiting).
- Otherwise: explain that the page is part of AttendFlow Desktop sign-in, and link to
  `/desktop/connect/`.
- No third-party scripts, no analytics, no network requests from the page. The built
  page's inline script must be allowed by the effective CSP.
- Hosting headers for `/desktop/oauth/**` (must override the site-wide values in the
  actual response): `Cache-Control: no-store`, `Referrer-Policy: no-referrer`,
  `X-Robots-Tag: noindex`. Served at the exact §1 URI with HTTP 200 (no redirect, so the
  query is never dropped). Don't change `trailingSlash`/`cleanUrls` host-wide.

## §4 Landing page `/desktop/connect/` (en + zh-cn)
- Says AttendFlow Desktop has no AttendFlow account: connecting means signing in with Zoom
  from the app; Zoom asks you to sign in first if you aren't.
- Primary button "Connect with Zoom" → `org.attendflow.desktop:/connect`.
- "Don't have AttendFlow Desktop yet?": the same download link and install steps as
  `/desktop/` (zip: extract and start `AttendFlowDesktop.exe` once), then "come back and
  click Connect with Zoom".
- Links: user guide (install-use-remove), privacy, support. Uses the site's normal layout.

## §5 Link registration
- **Packaging detection:** call `GetCurrentPackageFullName` with a zero-length buffer:
  `ERROR_INSUFFICIENT_BUFFER` = packaged, `APPMODEL_ERROR_NO_PACKAGE` = unpackaged, any
  other result = skip registration and log a sanitized diagnostic.
- **Unpackaged (zip):** on every start the launcher makes sure these `REG_SZ` values exist
  under `HKCU\Software\Classes\org.attendflow.desktop`, writing only values that differ:
  `(Default)` = `URL:AttendFlow Desktop`; `URL Protocol` = empty string;
  `DefaultIcon\(Default)` = `"<launcher full path>",0`;
  `shell\open\command\(Default)` = `"<launcher full path>" "%1"`. A failure is logged,
  never fatal.
- **Packaged (MSIX):** no registry writes. The manifest declares, under the existing
  `Windows.FullTrustApplication` application, `uap3:Extension Category="windows.protocol"`
  with `uap3:Protocol Name="org.attendflow.desktop" Parameters="&quot;%1&quot;"` and a
  `uap:DisplayName`; `xmlns:uap3` is declared and listed in `IgnorableNamespaces`. Gate:
  `MakeAppx` validation passes.

## §6 Launcher with a link argument
If `argv` has exactly one argument after the program name and it starts with
`org.attendflow.desktop:` (case-insensitive), the launcher parses it (§2) and never opens
a window itself:
1. Invalid link → message `bad_link`, exit.
2. `POST http://127.0.0.1:47812/api/link` with headers `Host: 127.0.0.1:47812`,
   `Origin: http://127.0.0.1:47812`, `Content-Type: application/json`, body
   `{"url":"<link>"}`; connect timeout 2 s, response timeout 5 s.
3. Outcomes:
   - 2xx → exit silently.
   - 4xx with a §7 JSON error → the matching message, exit.
   - Connection refused (no owner) → `/connect`: start the app as usual with
     `attendflow-cli.exe app --link <link>` (link passed as one process argument);
     `/focus`: start the app as usual with no link; `/oauth/callback`: message
     `no_pending_sign_in`. The loopback connect disables SYN retransmission
     (`SIO_TCP_INITIAL_RTO`) so refusal is reported at once, not after ~2 s.
   - Timeout, or a response that isn't a §7 JSON response (startup in progress, busy, or
     an unexpected listener) → message `unavailable`. Never start a second app.
4. Messages (message box, English line then Chinese line):
   - `no_pending_sign_in` / `state_mismatch`: "AttendFlow Desktop isn't waiting for this
     Zoom sign-in. Click Sign in with Zoom in the app and try again." /
     "出勤助手桌面版没有在等待这次 Zoom 登录。请在应用中点击“使用 Zoom 登录”后重试。"
   - `bad_link`: "This AttendFlow Desktop link isn't valid." / "这个出勤助手桌面版链接无效。"
   - `unavailable`: "AttendFlow Desktop didn't respond. Wait a moment and try again." /
     "出勤助手桌面版没有响应。请稍候再试。"
- The launcher logs a link as its action only (never the query).
- **Plain start (no link argument, v1.4):** the launcher forwards `/focus` exactly as in
  step 2. 2xx → exit silently (the running app came to the front). Any other outcome →
  start the app as usual with no link and no message; if another app owns the port, that
  start exits by itself (§7 D-011).

## §7 Receivers: `POST /api/link`
- **Who listens (D-011):** only a process that has bound `127.0.0.1:47812` itself. The
  `app` command confirms its own server bound before creating the window; if the bind
  fails, it logs and exits without opening a window (one app per user session). `app
  --link <link>` accepts only a valid `/connect` link and handles it once, after the
  server is bound and the window event loop is ready, exactly like a warm `/connect`.
- **Request checks:** method POST, `Host` exactly `127.0.0.1:47812`, `Origin` exactly
  `http://127.0.0.1:47812` (a narrower rule than the general `strict_origin`: no
  `localhost`, no configured extra origins), `Content-Type: application/json`, no CORS
  headers in the response. Failed Host/Origin → 403. Body over 8 KiB, malformed JSON or
  a link failing §2 → 400 `{"error":"bad_link"}`.
- **`/connect`** → 200 `{"ok":true,"action":"connect"}`. Restore and focus the window
  through the event loop (Windows may only flash the taskbar; acceptable). If not signed in
  and no attempt is pending, start sign-in exactly like the "Sign in with Zoom" button. If
  an attempt is waiting for its callback, re-open its authorize URL. If an attempt is
  exchanging its code, or the user is signed in, only focus. (D-010: an outside page may
  trigger this; the browser's open-app prompt is the user's confirmation.)
- **`/oauth/callback`** against the single current attempt (§8), validated and consumed
  atomically under one lock:
  - no attempt, attempt in loopback mode, or attempt already past waiting → 409
    `{"error":"no_pending_sign_in"}`.
  - `state` differs → 409 `{"error":"state_mismatch"}`; the attempt keeps waiting.
  - `state` matches + `code` → 200 `{"ok":true,"action":"oauth_callback"}`; the attempt
    moves to exchanging and the code is exchanged in the background.
  - `state` matches + `error` → 200 (same body); the attempt ends with reason
    `sign_in_denied` and a fixed message (Zoom's `error_description` is not shown raw).
  - The window is focused in every 200 case.
- **`/focus`** (v1.4) → 200 `{"ok":true,"action":"focus"}`. Restore and focus the window
  through the event loop, like `/connect`, but never start or re-open a sign-in.
- **Developer `auth login`** (web mode): before opening the browser it checks that
  `HKCU\Software\Classes\org.attendflow.desktop\shell\open\command` exists (else exits:
  "Run AttendFlowDesktop.exe once to register its link type, or use the loopback
  setting"), then binds `127.0.0.1:47812` (if taken: "AttendFlow Desktop is running: sign
  in from the app") and answers the same `POST /api/link` for `/oauth/callback` only (other
  valid links, `/connect` and `/focus`, → 400 `bad_link`). It honours `--timeout`.
- **Alternate ports:** `serve --port <p>` with `p != 47812` refuses a web-mode sign-in
  before opening the browser (409 `{"error":"web_sign_in_needs_port_47812"}`), pointing
  to the desktop app, `auth login`, or the loopback setting.

## §8 Sign-in attempts, modes and configuration
- **One attempt record** (per app process; the CLI has its own): mode (web or loopback),
  client ID, exact redirect URI, random `state`, PKCE verifier, monotonic deadline, and a
  phase: `waiting` → `exchanging` → done/failed. It is published before the browser opens.
  A new sign-in replaces only a finished attempt.
- **State matching (D-014):** Zoom returns only the first 5 characters of `state` with
  the public client ID and the HTTPS redirect (verified 2026-12-10: sent 32 characters,
  got 5). The attempt's `state` stays 32 random base64url characters. A returned `state`
  **matches** when it is at least 5 characters long and the attempt's `state` starts with
  it (full equality also matches). The same rule applies in web and loopback mode and
  wherever §7 says "`state` differs/matches". Shorter or non-prefix values are a mismatch.
  CSRF and code-injection protection rests on PKCE (RFC 9700 §2.1.1); `state` correlates
  the response with the current attempt.
- **Deadline:** 300 s for receiving the callback (reason `sign_in_timeout`); the exchange
  has its own bounded HTTP timeout (30 s).
- **Sign-out wording (D-015):** Zoom's revoke endpoint rejects public clients (`400
  invalid_client`), so revoke stays best effort and normally fails. The UI must not
  claim access was removed unless the response has `revoked: true`: the confirm dialog
  says it signs out on this computer and keeps attendance records; after a sign-out
  without revocation, the toast or a note says how to remove access fully: Zoom App
  Marketplace > Manage > Added Apps (`https://marketplace.zoom.us/user/installed`), opened
  in the system browser. English and Chinese. The revoke failure is logged once at info
  level, not as a warning.
- **Sign-out** invalidates the current attempt: an exchange finishing after sign-out (or
  after the attempt was replaced) must not save tokens. Use an attempt generation check
  under the token-store write.
- **Effective configuration:** each value comes from env, then `config.toml`, then the
  built-in default; an empty value counts as unset.
  - `client_id`: `ATTENDFLOW_CLIENT_ID` → file → built-in.
  - `redirect_uri`: `ATTENDFLOW_REDIRECT_URI` → file → §1 web URI. Must be an `https://`
    URL. A loopback value loaded from an existing file (the old default) is replaced by the
    web default in memory with one warning in the log, never turned into loopback mode.
  - **Hidden loopback setting (D-005):** `ATTENDFLOW_LOOPBACK_REDIRECT_URI` → file key
    `loopback_redirect_uri` → empty. Must be `http://127.0.0.1:<port>/<path>` or
    `http://[::1]:<port>/<path>` (numeric only). When set, sign-in uses the loopback
    listener with a fresh ephemeral port (as today), and `/api/link` callbacks get
    `no_pending_sign_in`. It only works with a client ID whose Zoom allow list contains
    that URL, i.e. a separate private development app.
  - The loopback listener validates `state` before looking at `code` or `error`; a
    mismatched or malformed request is answered with an error page and does not consume
    the attempt.
- `config init` gets `--loopback-redirect <url>`. `config show` prints the effective
  client ID with its source (env, file or built-in), the mode, and the redirect URI.
- **Logging and errors:** `app.log` prints client ID, mode and redirect URI per attempt.
  Never log or put into error messages `code`, `state`, the verifier, tokens, the
  authorize URL's query, or a link's query (this includes the browser-open failure, which
  today embeds the authorize URL).

---

# Milestone RG: roster groups (v2.0, 2026-12-12, D-018..D-023)

§9–§13 apply to **both** apps: AttendFlow (zoom-tracker, Zoom App) and AttendFlow
Desktop. They are the same feature with the same data, rules and wording. Where an app
detail differs, the section says so.

## §9 Data model
- A **group** is `{ "code": string, "name": string }`.
  - `code`: what attendance tables, filters, exports and profile rules use.
  - `name`: information only. It shows in tooltips, the Groups tab and pickers. It may be `""`.
- Roster people are unchanged: `person.group` holds a group **code**. `""` means Ungrouped.
  The internal sentinel `__UNGROUPED__` and the UI key `未分组` keep their current meaning.
- Meeting profiles are unchanged: `includedSubgroups` and `groupSortOrder` hold
  **patterns**. A pattern is either an exact code or contains `*` (the existing wildcard,
  case-sensitive). The engine and session logic don't change. Attendance rows keep
  `group` = code.
- **Storage**
  - Desktop: a new config document `groups` (a JSON array of groups), revisioned like
    `roster` / `aliases` / `profiles`.
  - AttendFlow: a new Dexie table `rosterGroups` with primary key `&code`, added in a new
    schema version. It follows the same local sync path as `rosterPeople` (main client ↔
    in-meeting instance, and anything else that copies `rosterPeople`).
- **Backups:** both apps' full backups get a top-level `rosterGroups` array of groups.
  - A backup without it still imports; the groups are derived (§11).
  - Desktop's AttendFlow-backup import reads `rosterGroups` too.
- Array order is not meaningful. UIs sort groups by code (`localeCompare`, `zh-CN`, numeric).

## §10 Validation (D-021)
- `code`:
  - Trimmed.
  - 1–32 characters (Unicode scalar values).
  - Must not contain `*`, `,`, `，`, `、`, `;`, `；`, a line break or another control character.
  - Must not equal `__UNGROUPED__`, `未分组` or `Ungrouped` (any case).
  - Unique **ignoring case** (Unicode lowercase). Any script is allowed (中文 OK).
- `name`: trimmed, 0–80 characters, no line breaks or control characters.
- **Legacy values:** a value that is already in the data before RG is kept as-is, even
  when it breaks the code rules or collides with another code by case.
  - The Groups tab marks such a code "Invalid code — rename it" / "代码无效，请重命名".
  - It keeps working everywhere.
  - Any **new or edited** code must pass the rules.
- **Desktop server:** validates every write to `groups`. A `roster` write whose new group
  value isn't valid is rejected with the existing validation-error shape, unless that
  exact value already exists in `groups`.

## §11 Invariant and migration (D-020)
**Invariant:** every non-empty, trimmed `person.group`, and every profile pattern without
`*`, exists in the groups list (exact, case-sensitive). A missing one is added with
`name: ""`.

- **"Ensure groups"** is one idempotent function per app.
  - It adds missing groups and never removes or renames anything.
  - It runs on app start (desktop server startup; AttendFlow DB open) and after every
    write that can add a code: roster save, bulk edit, roster CSV import, profile save,
    profile import, backup restore and example data. On the desktop server it runs in the
    same request as that write.
- This *is* the migration for existing users: on first start the groups list is filled
  from the roster and profiles. Existing records and their rows are never changed.

## §12 Operations
All multi-document changes are atomic: one desktop request using revision checks (409 on a
stale revision, as today), or one Dexie transaction.

- **Add / edit name:** validated per §10.
- **Change code** `from → to` (D-019), with an optional new name in the same operation:
  - `to` must be valid and unique. A case-only change of the same group is allowed.
  - Roster people whose `group === from` → `to`.
  - Profile patterns equal to `from` (exact) → `to`, in both `includedSubgroups` and `groupSortOrder`.
  - Wildcard patterns are not changed. Before confirming, the UI lists every wildcard
    pattern that matches `from` but not `to` ("will no longer match").
  - Past records, the live session's captured profile snapshot and aliases are not changed.
- **Delete group** `code` (D-022):
  - Its roster people become Ungrouped (`""`).
  - Profile patterns equal to `code` (exact) are removed.
  - Wildcards stay.
  - Before confirming, the UI shows the member count and the affected profiles.
- **Groups CSV**
  - Headers: `code`/`分组代码`, `name`/`分组名称`, `delete`/`删除`.
  - Export writes `code,name` (localized headers follow each app's existing export language rule).
  - Import uses the app's existing preview → commit flow. A row matches an existing group
    by code, ignoring case. A matched row updates the name (a blank name keeps the
    current one). A new code adds a group. `delete` = yes/true/1/是 deletes with the cascade above.
  - Import never renames codes.
- **Desktop routes:**
  - `GET/PUT /api/config/groups` (whole list with revision, like the other config keys).
  - `POST /api/groups/rename` with body `{from, to, name?}` → 200 with the new revisions of `groups`, `roster`, `profiles`.
  - `POST /api/groups/delete` with body `{code}` → same response shape.
  - `/api/config/groups/import/preview`, `/import/commit` and `/export`, following the
    existing `/api/config/:key/...` routes.
  - Errors use the existing JSON error shape. Rename and delete return 404 for an
    unknown code, 400 for an invalid `to` and 409 for a code conflict.
- **Example data:** the bundle gets a `rosterGroups` list (§13). Loading it adds or
  updates those groups by code.

## §13 UI and wording (D-018, D-023)
- **Wording**

  | Item | EN | ZH |
  |---|---|---|
  | Fields | **Group code** | **分组代码** |
  | | **Group name** | **分组名称** |
  | Configuration tab | Groups | 分组 |
  | Attendance and filter column headers (show the code) | Group | 分组 |
  | Ungrouped | Ungrouped | 未分组 |
- **Groups tab** in Configuration, placed after Roster and Aliases. Its table shows:
  Group code | Group name | Members (roster people with this code; inactive ones counted
  separately, e.g. "5 (1 inactive)") | Profiles (how many profiles reference it exactly).
  It has add, edit (code and name in one form; a code change shows the §12 confirm
  summary), delete (confirm summary), CSV import/export and a search box.
- **Group picker** (roster add/edit and bulk edit):
  - A searchable dropdown listing `code — name`, plus "Ungrouped".
  - Bulk edit also offers "Keep current".
  - Typing a valid code that doesn't exist offers "Create group “X”", which adds it with
    an empty name. An invalid typed code shows the §10 reason.
- **Profile editor:** `includedSubgroups` and `groupSortOrder` become chip inputs.
  - Pick existing codes from the same searchable list, or type a pattern with `*`.
  - A typed exact code that doesn't exist is allowed and created through ensure-groups.
  - Group sort order chips can be reordered by drag and by keyboard-accessible move up/down buttons.
  - The profiles table shows its patterns as chips.
- **Tooltips:** wherever a group code is shown, hovering (and keyboard focus where the
  element is focusable) shows the group name:
  - attendance tables (live and record detail);
  - filter options and chips;
  - roster table;
  - profile chips;
  - exports preview, if shown.
  - No tooltip for Ungrouped or for an empty name.
  - A wildcard chip's tooltip lists the codes it matches.
- **Search (D-023):** every search box or filter that matches groups matches the code
  **or** the name, case-insensitively:
  - Groups tab;
  - roster table group filter;
  - attendance-table group filters and chip filters;
  - pickers.
- **CSV exports of attendance are unchanged:** the `group` column = code, with no name column.
- Desktop only: popups positioned from viewport coordinates convert through
  `src/lib/css-zoom.ts` and must work at UI zoom 1.45. zh detection uses `startsWith('zh')`.

### §13.1 Example data
Both apps, both languages:

| EN code | EN name | ZH code | ZH name |
|---|---|---|---|
| `STAFF-ADM` | Administrative staff | `员工-行政` | 行政人员（校长室、教务处、财务） |
| `STAFF-TCH` | Teaching staff | `员工-教师` | 任课教师 |
| `STAFF-SUP` | Support staff (IT, facilities) | `员工-后勤` | 后勤保障（信息技术、总务） |
| `STU-HS` | High school students | `学生-高中` | 高中部学生 |
| `STU-MS` | Middle school students | `学生-初中` | 初中部学生 |
| `STU-ES` | Elementary school students | `学生-小学` | 小学部学生 |

- The EN profiles change from `Staff-*` to `STAFF-*`, from `Students-*` to `STU-*`, and
  their exact entries to match.
- Profile editor placeholders follow the same codes.
- The ZH codes stay as they are; only names are added.

## §14 Amendments after review RGC (v2.1, 2026-12-12, D-024..D-025)
These rules **take precedence** over §9–§13 wherever the two differ.

1. **History (RGC-01, D-024):**
   - AttendFlow ended records keep their stored rows; a cascade never rewrites them.
   - Desktop native records are re-derived from events plus the *current* config. That's
     existing behavior and stays: after a rename, past Desktop records show the new code;
     after a delete, its former members show as Ungrouped.
   - Live sessions in both apps keep today's behavior: they re-derive from current config.
     Because a cascade updates roster and profiles together, the live view stays
     consistent.
   - The Desktop Groups-tab confirm summary for rename and delete says: "Past records
     show the change too" / "历史记录也会显示此更改".
2. **Identity and Ungrouped (RGC-02):**
   - Identity is the **trimmed** string (the engines' trim), compared case-sensitively.
     This applies to counts, cascades, ensure-groups and tooltip lookup.
   - Lowercase is used only for new-code collision checks and for search.
   - `""`, whitespace-only and the exact sentinel `__UNGROUPED__` all mean Ungrouped and
     are never derived as groups. New writes store `""` for Ungrouped, including
     AttendFlow, which writes `__UNGROUPED__` today. Existing `__UNGROUPED__` values keep
     working.
   - Migration keeps legacy strings intact, apart from trimming for identity.
   - Every member of a legacy case collision is flagged.
   - A literal legacy roster code containing `*` is kept and flagged. In profile lists, an
     entry with `*` is always a wildcard.
   - Existing legacy codes can be selected in pickers and their names edited.
   - Invalid **new** codes are rejected in ordinary saves and imports. Legacy values are
     grandfathered on upgrade and in backup/restore.
3. **Desktop atomicity and staleness (RGC-03):**
   - `POST /api/groups/rename`, `POST /api/groups/delete` and the Groups CSV commit carry
     `expectedRevisions: {groups, roster, profiles}` from the reviewed state. The server
     recomputes the operation and checks and writes all three in one `put_docs_atomic`
     transaction.
   - Success: `200 {"revisions":{"groups":n,"roster":n,"profiles":n}}`.
   - A stale revision: `409 {"error":"stale_revision","key":"<doc>","revision":n}` with no
     writes. The UI reloads and asks again.
   - A taken code: `409 {"error":"code_conflict"}`.
   - `PUT /api/config/groups` may only add groups or edit names. Removing a group or
     changing a code through it → 400.
   - Roster and profile writes run ensure-groups in the same transaction.
   - Every new route uses the existing `api_origin` guard.
4. **Delete must not widen a profile's scope (RGC-04, D-025):**
   - A delete is refused (`409 {"error":"would_widen_profile","profiles":[ids]}` on
     Desktop; a blocking message in AttendFlow) when it would empty a profile's previously
     non-empty `includedSubgroups`.
   - The message names the profiles and says to change them first.
   - Groups CSV `delete` rows hit by this rule are errors in the preview.
   - Removing the code from `groupSortOrder` is always allowed and is listed separately in
     the summary.
5. **Backups and presets (RGC-05):**
   - Backup `version` stays 3. Add an optional top-level `rosterGroups` to each app's
     existing format.
   - Full restore, and Desktop preset import, *replace* the groups list with the incoming
     one (an empty list if it's missing), then run ensure-groups over the incoming roster
     and profiles in the same transaction.
   - A malformed array, or exact duplicate codes, → reject before any write. Legacy codes
     and case variants are preserved.
   - Preview counts include groups.
   - Desktop preset `expectedRevisions` includes `groups`. Reset clears groups.
   - The Desktop preset UI (`SettingsPage.svelte`) forwards `rosterGroups`.
   - Record-import behavior is unchanged.
6. **AttendFlow Dexie and sync (RGC-06):**
   - Upgrade both existing Dexie databases (main and companion-meeting) in place with a
     new version that adds `rosterGroups`.
   - Main owns durable group edits.
   - `CONFIG_SNAPSHOT` includes `rosterGroups`, read in the same read transaction as
     roster, profiles and `configVersion`.
   - Group-affecting writes and the `configVersion` bump commit in one transaction.
   - Meeting replaces its list from the snapshot and runs ensure-groups in the same apply
     transaction. A snapshot without the field (older sender) → derive.
   - Main keeps authority over the version comparison. Firestore is not involved.
7. **Profile pattern syntax (RGC-07):**
   - Chip entries are single tokens. Only ASCII comma and newline split pasted text in a
     chip input. The other separators in §10 are restrictions on codes, not delimiters.
   - Existing tokens are preserved unchanged through edits.
   - An exact token is validated as a code, with the legacy exception.
   - A new wildcard token uses one grammar in both apps: `*` is the only operator, and
     consecutive `*` are treated as one. Desktop's current rejection of `?`, `[]`, `{}`
     and `**` is relaxed to this grammar for new tokens only where needed to stay
     consistent.
   - Warnings and wildcard tooltips use each app's runtime matcher.
8. **CSV (RGC-08):**
   - Groups CSV: comma-delimited, quoted cells preserved (no global `，` rewrite on this
     path).
   - Export headers are `code,name` (EN) or `分组代码,分组名称` (ZH). `delete`/`删除` is an
     optional import column.
   - Matching: exact stored code first, then a unique lowercase match. An ambiguous match,
     a repeated target or an unrecognized non-blank delete flag is an error.
   - A blank name keeps the current name.
   - Roster CSV keeps its `group`/`分组` headers. In both apps a blank group cell on an
     update keeps the current group. `__UNGROUPED__`, `未分组` or `Ungrouped` explicitly
     clear it (AttendFlow changes its current blank-clears behavior).
   - AttendFlow's `，` rewrite must no longer corrupt quoted group values.
9. **More surfaces (RGC-09):**
   - Group filter options also include codes found in the displayed rows, so historical
     codes that are no longer in config still appear.
   - Tooltip and search lookups are by exact code, falling back to the code alone when
     there is no name.
   - Desktop: the record detail group mapping (today it maps by `name`), the combined
     roster search and the record profile summary.
   - AttendFlow: the reconciliation roster picker (`SearchableRosterSelect`), live and
     record profile summaries, the archive analytics group column and search, and the
     roster/profile import previews.
   - Exact chip selection stays keyed by code.
10. **Example data (RGC-10):**
    - An exact example code updates that group's name.
    - A case-only collision with an existing code aborts the whole seed with a conflict
      message.
    - Existing roster, alias and profile seed-collision behavior is unchanged
      (AttendFlow's seed stays append-only for those).
    - Both Desktop example-data entry points (`api.ts`) send `rosterGroups`, and it's
      committed with the rest of the seed.

## §15 Amendments after review RG2R (v2.2, 2026-12-12)
1. **Clear tokens vs legacy codes (RG2R-02):**
   - In a roster CSV group cell, a value that exactly equals an existing group code (after trimming) always means that code.
   - Only otherwise do `__UNGROUPED__`, `未分组` and `Ungrouped` (any case) clear the group.
2. **Roster export round trip (RG2R-04):** roster CSV export writes `未分组` (ZH export) or `Ungrouped` (EN export) for an ungrouped person, never an empty cell. Re-importing an export therefore restores every assignment.
3. **Stale drafts (RG2R-01):**
   - A roster or profile save (single and bulk) may only overwrite `group` / `includedSubgroups` / `groupSortOrder` values the operator actually changed. Alternatively it is rejected when the config changed since the draft opened.
   - Either way, a draft opened before a rename or delete can't restore the old code.
   - Desktop: the existing revision check on `PUT /api/config/roster|profiles` already rejects stale writes. The UI must reload and keep the operator's edits, not resend stale data blindly.
4. **Collision fallback (RG1R-04, D-026):** if a group with the exact code `未分组` (ZH export) or `Ungrouped` (EN export) exists, which is only possible for a legacy code, the export writes `__UNGROUPED__` for ungrouped people instead. `__UNGROUPED__` is never a group code (§14.2), so the round trip stays unambiguous.
5. **Fullwidth comma in exports (RG1R-05, RG2R-03):** roster CSV export quotes any cell that contains `，`, in addition to `,`, `"` and line breaks.
