# Handoff — Zoom Plugin SDK companion

Repo: `C:\Users\Ruoshui\code\zoom-plugin-attendance` (git, branch `main`).
Read with: [SETUP.md](SETUP.md) (versions, Marketplace config),
[ARCHITECTURE.md](ARCHITECTURE.md) (interop rules),
[SDK-NOTES.md](SDK-NOTES.md) (API inventory + **in-meeting observations**).

## 0. Status (2026-11-17, second session)

**Go/no-go answered: GO.** In live meetings, a non-host attendee's companion
received the full participant list (`SYNC_ALL`, `GetParticipantsList`) and
live `ADD/LEFT/UPDATE_USER` events. That is the capability the Zoom Apps
route (AttendFlow) lacks without host/co-host. Details, latencies and design
caveats (unstable user ids, ~3 min ghost after killed clients, toolkit null
right after connect) are in SDK-NOTES "In-meeting observations".
Next: design the tracker (name-keyed sessions, ghost-tolerant leave times,
reconnect/meeting-change handling) and close the unverified items listed there.

### Desktop app status (2026-11-17, end of session)

**Phase 2 (AttendFlow parity) essentially complete** on main:
- Engine: `attend-engine` `derive` = AttendFlow exactly (56/56 generic, 448/448 roster /
  decision variants); one derivation path companion events → SessionRecord → derive.
- Companion: resume after restart (incl. quiet meetings via 30 s heartbeat), never resume
  an ended meeting, stale records closed, every config write validated against engine
  types (422 instead of breaking all records).
- UI (WebView2 `attendflow-cli app` / browser `serve`): Live (generic/roster, profile
  selector + late/return overrides), Name Matching panel (match/guest/split/keep/revert
  with atomic alias side effects), Records table + tabbed record detail (overview,
  attendance, name matching, settings, name changes, entry/exit, raise hand, manual
  attendance), per-record exports (JSON v3, summary CSV zh/en, manual CSV), Configuration
  (roster, aliases, profiles: CRUD, bulk, CSV/JSON import with preview, exports), Settings
  (languages, UI size, example data, backup/restore, clear). Full zh/en localization
  (test guards against hard-coded English). Screenshot audit: apps/desktop-ui/scripts/screenshots.mjs.
- Deliberate deviations: waiting-room time is not attendance (`waitingRoomMinutes`,
  `waitingRoomOnly`); no record continuation after a meeting ends.

**Open:**
- Publishing (branch `release-prep`, 2026-11-18): in-app Zoom sign-in/sign-out, built-in
  client ID, launcher, zip/MSIX packaging; website + user guide in zoom-tracker branch
  `desktop-pages`. Owner steps and status: [publishing/README.md](publishing/README.md).
  Not yet verified: SDK IPC inside the MSIX container (Zoom Workplace was signed out during
  the test: `IPC_STATUS_CONNECT_TIMEOUT` both packaged and unpackaged).
- Live run as a NON-host (needs a meeting the owner does not host).
- Small: default profile name is created in English ("All participants"); end reason is
  "left" even when the host ended the meeting (Zoom reports the same status sequence);
  `scriptsuild.ps1` `pnpm install` fails non-interactively when node_modules is a junction.
- Phase 3 (Plugin-SDK extras): auto-admit roster matches from the waiting room (host),
  unknown-arrival alerts, tray + background capture, autostart, installer/package.

## 1. What was installed

| Item | Action |
|---|---|
| Rust 1.100 MSVC, VS 2022 Build Tools 17.14 (MSVC 14.44, WinSDK 10.0.26100), Git, Zoom Workplace 7.2.5 | already present, reused |
| VS component **C++ ATL/MFC** | **added** (for PSDKTest). Needed Defender CFA allow-listing of the VS Installer exes (owner-approved) |
| Zoom Plugin SDK Windows **7.2.0.3001** | downloaded by owner, extracted to git-ignored `vendor\` |
| Marketplace | new dev **General app** (AttendFlow untouched), Use Public Client OAuth, scope `plugin_sdk:read:connection_meta`, PKCE redirect `http://127.0.0.1:47811/callback` |

Nothing else (no second VS, no v142, no vcpkg, no extra CMake).

## 2. What builds

- Official `PSDKTest.sln` Release|x64 with toolset override v143 → `vendor\...\x64\bin\PSDKTest.exe`.
- Rust workspace: `attendflow-cli` (engine + CLI), `zoom-bridge` (C ABI + C++ adapter linked to the real SDK, delay-loaded), `zoom-auth` (PKCE/loopback/DPAPI).

## 3. What was experimentally verified (not just compiled)

| Check | Result |
|---|---|
| PSDKTest launches, loads `zToolSuiteIPCProxy.dll` + deps | yes (closed without Init) |
| SDK DLL Authenticode | valid, Zoom Communications, Inc. |
| 22 unit tests (UTF-8/16 incl. Chinese/emoji, callback path, C++ exception boundary, user-list marshalling, PKCE RFC vector, loopback E2E, DPAPI) | pass |
| OAuth PKCE login (public client, loopback, ephemeral port) | **success**; token scope `plugin_sdk:read:connection_meta`; stored DPAPI-encrypted |
| SDK auth + IPC with running Zoom Workplace | **`AUTH_RESULT_SUCCESS` + `IPC_STATUS_CONNECTED`**, callbacks on the SDK init thread |
| `pwsh -NoProfile -File scripts\verify.ps1 -Connect` | all steps PASS |
| Repo hygiene | no SDK binaries / credentials tracked |

In-meeting results (second session) are in SDK-NOTES "In-meeting observations".

## 4. What still needs the owner

- A **test meeting** (owner-controlled, not a church meeting) for in-meeting experiments, ideally with a second test account to act as the non-host participant.
- Re-login if tokens expire unrefreshable (refresh is automatic; refresh tokens last 90 days): `.\scripts\run.ps1 auth login`.
- The OAuth user must equal the Zoom Workplace signed-in user (else `AUTH_RESULT_VERIFY_USER_FAILED`).

## 5. Interfaces for the participant / chat investigation

Participants (all wired through the bridge already):
- `Session::participants(Default)` → `IMeetingToolkit::GetParticipantsList()` (sync, SDK-owned vector, copied).
- `Session::myself`, `Session::meeting_info` (topic/number/type; password + join URL deliberately not exposed), `Session::meeting_status`.
- `Event::UserStatus { action: SYNC_ALL|ADD_USER|LEFT_USER|UPDATE_USER, users, .. }` from `OnUserStatusChanged` → join/leave tracking.
- Not yet wired (headers): `GetAttendeeList`, `GetSpotlightedUserList`, `GetUserByUserID`, `GetUserRoleByUserID` (async), `GetWaitingRoomUserList`.
- User fields: id (meeting-scoped), name, host/myself/attendee/muted/video/talking/raised-hand/waiting-room, audio type. **No email or persistent id; no join time** (timestamp events yourself).

Chat: **no documented API delivers incoming chat content** (only `SendChat`,
unread count, chat-window state, privilege). Undocumented DLL exports
(`SetConfChatCallBack` etc.) exist but are out of scope by policy.

## 6. Suggested first experiments

1. Owner hosts a test meeting with Zoom Workplace; run `.\scripts\run.ps1 participants --watch 120` → record whether the full list + `SYNC_ALL` arrive for the **host**.
2. Repeat as a **plain attendee** (companion runs on the attendee's machine, attendee's own token) → the core question: is `GetParticipantsList` complete / restricted for non-hosts? Compare with what the Zoom UI participants panel shows.
3. Join/leave a third account; confirm `ADD_USER` / `LEFT_USER` payloads and timing; check id stability across rejoin.
4. Breakout rooms / waiting room: `MeetingInstance::NewBreakout`, `IN_WAITING_ROOM` flag.
5. Webinar: `GetAttendeeList` as panelist vs attendee.
6. Chat: confirm only unread-count events arrive when messages are received.
Record all results in `docs/SDK-NOTES.md` (Empirical observations).

## 7. Known limitations / problems

- SDK runtime must be beside the exe (silent failure otherwise) — `scripts\build.ps1` handles it; plain `cargo build` alone does **not** sync it (use the script, or `doctor` will flag it).
- Marketplace: plain "OAuth redirect URL" rejects loopback/localhost; only the **PKCE OAuth Redirect URL** field accepts `127.0.0.1`, and only the **public client ID** receives it. Loopback redirects may be rejected at Marketplace publishing review (dev only).
- PSDKTest project targets v142; we override to v143 on the command line.
- SDK is process-global: one `Session` per process.
- `OnIPCConnectStatusChanged` error text encoding undocumented (treated as UTF-8, lossy).
- Every bridge query has a 30 s timeout; synchronous SDK calls run on the SDK thread.
- Cargo 1.100 uses a new build-dir layout (test exes under `target\debug\build\...`); don't rely on `OUT_DIR` ancestry.

## 8. Exact commands

```powershell
cd C:\Users\Ruoshui\code\zoom-plugin-attendance
.\scripts\setup.ps1 -CheckOnly                 # prerequisites
.\scripts\extract-sdk.ps1                      # only after a new SDK zip
.\scripts\build-demo.ps1 -Launch               # official sample
.\scripts\build.ps1                            # Rust build + SDK runtime sync
.\scripts\test.ps1                             # tests + selftest
.\scripts\run.ps1 doctor
.\scripts\run.ps1 auth status                  # / auth login / auth logout
.\scripts\run.ps1 connect --seconds 20         # auth + IPC check (Zoom Workplace running)
.\scripts\run.ps1 participants --watch 60      # ONLY in a test meeting
pwsh -NoProfile -File .\scripts\verify.ps1 -Connect -BuildDemo
.\scripts\package.ps1                          # dist\AttendFlowDesktop\ (exe + bin)
```

## 9. Local companion server

`serve` owns one long-lived Plugin SDK session and exposes the protocol in
[BRIDGE-PROTOCOL.md](BRIDGE-PROTOCOL.md). It binds only to loopback:

```powershell
$env:ZOOM_PLUGIN_SDK_DIR = 'C:\path\to\zoom-plugin-sdk-windows-7.2.0.3001\x64'
.\scripts\build.ps1
.\scripts\run.ps1 serve
.\scripts\run.ps1 serve --port 47812 --ui C:\path\to\attendflow\dist --open
.\scripts\run.ps1 serve --allow-origin http://localhost:5173
```

Default HTTP/WebSocket endpoint is `127.0.0.1:47812` and `/bridge`. With
no `--ui`, the root serves a live status page. `Ctrl+C` flushes the meeting
JSONL and shuts down the SDK session. Per-instance logs and `current.json`
are written to `%LOCALAPPDATA%\AttendFlowDesktop\meetings\`; a matching meeting
can resume for 15 minutes after a process restart.

### AttendFlow Desktop

`scripts\build.ps1` runs `pnpm install --frozen-lockfile` and builds
`apps\desktop-ui`, then copies it into `target\debug\ui` (or `target\release\ui`).
`scripts\package.ps1` includes `ui\` beside the release executable. Run
`attendflow-cli app` to open the native **AttendFlow Desktop** WebView2 window;
closing the window exits. Use `attendflow-cli serve --fake --ui apps\desktop-ui\dist`
for UI/API work that must not initialize the SDK. `pnpm dev` proxies `/api` and
`/bridge` to `127.0.0.1:47812`; run the server with
`--allow-origin http://localhost:5173` for that development origin.
The fake mode seeds a two-person demo meeting in a process-specific temp folder and
does not touch the normal application database or start an SDK session.

SQLite data lives at `%LOCALAPPDATA%\AttendFlowDesktop\data.db`; the existing
`%LOCALAPPDATA%\AttendFlowDesktop\meetings\*.jsonl` files remain the append-only
event backup and are imported idempotently when the server starts. Config docs
and meeting states are revisioned. The desktop record endpoint now uses
`EngineRecordProvider` backed by `crates\attend-engine`; the stub remains available
for tests. Ingestion produces an AttendFlow-shaped SessionRecord and derives rows
and summary through the same engine path as the parity fixtures.

### In-meeting experiment console

Use `lab` only in an owner-controlled test meeting. It authenticates/attaches to
Zoom Workplace, logs every event and command result as JSONL, and prints a
join/leave ledger when exiting. Set `ZOOM_PLUGIN_SDK_DIR` to the x64 SDK root
before building in a worktree where the ignored SDK is unavailable.

```powershell
$env:ZOOM_PLUGIN_SDK_DIR = 'C:\path\to\zoom-plugin-sdk-windows-7.2.0.3001\x64'
.\scripts\build.ps1
.\scripts\run.ps1 lab                         # interactive; default log under %LOCALAPPDATA%\AttendFlowDesktop\lab
.\scripts\run.ps1 lab --log .\attendee.jsonl # choose log
.\scripts\run.ps1 lab --script .\experiment.txt
.\scripts\run.ps1 lab --exec 'status; list; poll 5; sleep 30; poll 0; quit'
```

Commands include `status`, `info`, `me`, `list`, `attendees`, `spotlit`,
`waiting`, `user <id>`, `role <id>`, `roles`, `start`, `join`, host/cohost
operations, `admit <id>`, `admitall`, `wr [on|off]`, `unread`, `leave`, `end`,
`poll <seconds>`, `note <text>`, `sleep <seconds>` (non-blocking: events, ledger
and polls continue), `help`, and `quit`. Poll output records added, removed, and renamed
user IDs with the full current snapshot.

Debugging: VS Code launch configs "attendflow-cli connect/doctor (MSVC debugger)"
(`cppvsdbg`), `RUST_LOG=debug`. Adapter source: `crates/zoom-bridge/native/zc_sdk.cpp`
(add new SDK calls there + `zc_bridge.h` + `src/ffi.rs` + a `Session` command).

### Name matching panel implementation (2026-11-17)

The roster-mode live view has a Name Matching panel with pending participant cards,
quick candidate match / guest / shared-name actions, a searchable manual roster match,
split-person selection, name-change decisions, resolved decision labels, and Revert.
The matching navigation badge counts unmatched rows and undecided name-change events;
the Ignored summary opens the panel. Record detail uses the same component read-only.

Decisions are stored in revisioned meeting state as `reconciliationDecisions` using
AttendFlow action names. `/api/meetings/:id/reconciliation` applies match alias
upserts or guest/split alias removals in the same SQLite transaction as the state
write. Alias validation rejects canonical-name and cross-person nickname conflicts
before either document changes. Revert removes the decision and leaves aliases in
place. A stale revision returns 409 for the UI's single refetch-and-retry attempt.
The record endpoint derives rows from the updated state and emits `record_updated`.

Verification: `scripts/test.ps1` passed, including roster derivation parity (448
variants), general parity (56 records), 29 companion tests, and the companion
self-test. The Name Matching component tests were added but `pnpm check` / `pnpm
build` could not run in this worktree because `node_modules` is absent and the
locked Svelte package tarball is not cached for offline installation. No SDK
session was started.

### Record detail activity and exports (2026-11-17)

The desktop UI reuses `RecordActivity` in live and record views for overview,
auto-attendance filters/sorting, read-only matching, settings, name changes,
entry/exit events, raise-hand activity, and manual snapshots. Manual snapshots
store participant identity, meeting/waiting-room location, and current match
status. Raise/lower callbacks are deduplicated by state transition; the initial
participant snapshot preserves hands that were already raised when observation
began. Captures require at least one currently raised hand.

Record exports are generated by the companion in one Rust module. JSON bundles
use `{version: 3, exportedAt, session}`; summary and manual-record CSVs use
AttendFlow headers and UTF-8 BOMs, with waiting-room minutes appended to summary
CSV. Downloading updates the revisioned state and records-list status.

Verification: `scripts/test.ps1` passed (79 Rust tests, one informational ignored
Zoom-Apps ingestion test, plus companion self-test); `pnpm check` passed with 0
errors and 0 warnings; `pnpm test --run` passed 13 tests in 6 files; `pnpm build`
passed. No real SDK session was started.

### Guest participants for experiments

`tools/guest-bot` joins web-client guests (Playwright + installed Chrome).
Zoom's reCAPTCHA bot check blocks fresh automated profiles; the bot uses one
persistent profile per guest name, a warm-up page view, human-paced input,
and retries with backoff when "Automated bots aren't allowed" appears.

```powershell
cd tools\guest-bot; pnpm install
$env:GRACEFUL = '1'                                   # click Leave instead of killing the browser
$env:JOIN_BASE = 'https://us06web.zoom.us/wc/join/'   # match the meeting's zone
node guests.mjs <meetingId> <passcode> "TestGuest-A@0@60" "测试-B@20@90"   # name@startDelay@stay (s)
```

