# AttendFlow Desktop

A Windows app that records attendance for Zoom meetings while it runs: who joined, who
left and came back, who was late, plus camera, microphone, reactions and "Yes" feedback.
It works even when you are a regular participant, not only the host. Everything stays on
your computer: there is no AttendFlow server or account.

AttendFlow Desktop is the Windows companion to [AttendFlow](https://www.attendflow.org), the
Zoom App. It talks to the installed **Zoom Workplace** client through the official **Zoom
Plugin SDK** (local IPC).

- Website and download: <https://www.attendflow.org/desktop>
- User guide: <https://docs.attendflow.org/desktop/overview/>
  ([Install, use and remove](https://docs.attendflow.org/desktop/install-use-remove/),
  [Desktop-only features](https://docs.attendflow.org/desktop/desktop-features/))
- Privacy: <https://www.attendflow.org/privacy> · Support: <https://www.attendflow.org/support>

## Features

- **Live attendance**: a participant list that updates as people join and leave. In
  roster mode it shows who is present, late, left early or absent.
- **Records**: one record per meeting, searchable, renameable, and exportable as CSV or
  JSON. Late and left-early rules come from meeting profiles.
- **Roster and name matching**: Zoom display names (such as "Liam's iPhone") are matched
  to roster people, and the matches are remembered.
- **Camera, microphone, reactions and feedback**: per-person minutes and counts, and a
  "Yes" check-in since any time you choose.
- **Proof screenshots** (optional): gallery-view screenshots saved with the record.
- **Compact view** and **Keep window on top**, so it can run beside the meeting.
- English and Simplified Chinese UI (出勤助手桌面版).
- **Moving from the Zoom App**: restore an AttendFlow full backup, or import records.

Requirements: 64-bit Windows 10 or 11, Zoom Workplace for Windows 7.0.2 or later, and a
Zoom account. Sign in to Zoom once from the app.

## How it works

```text
AttendFlowDesktop.exe          windowless launcher (Start menu / MSIX entry point)
  └─ attendflow-cli.exe app    one process: engine + local server + WebView2 window
       ├─ zoom-bridge           safe Rust API ── extern "C" ── thin C++ adapter
       │    └─ zToolSuiteIPCProxy.dll (official Zoom Plugin SDK, delay-loaded)
       │         └─ local IPC ── Zoom Workplace
       ├─ zoom-auth             OAuth 2.0 + PKCE, app-link callback, DPAPI token store
       ├─ attend-engine         attendance rules (sessions, late / left early, reactions)
       ├─ attend-store          SQLite: meetings, events, roster, profiles
       └─ HTTP + WebSocket on 127.0.0.1 ── UI (apps/desktop-ui, Svelte)
```

The only outbound network traffic is Zoom sign-in, token refresh and sign-out
(`https://zoom.us/oauth/...`). Details:
[docs/NEW-APP.md](docs/NEW-APP.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md),
[docs/BRIDGE-PROTOCOL.md](docs/BRIDGE-PROTOCOL.md).

## Where data lives

| Path | Contents |
|---|---|
| `%LOCALAPPDATA%\AttendFlowDesktop\data.db` | Records, roster, name matching, profiles (SQLite) |
| `%LOCALAPPDATA%\AttendFlowDesktop\meetings\` | Append-only event log per meeting (`<instanceId>.jsonl`) |
| `%LOCALAPPDATA%\AttendFlowDesktop\captures\` | Proof screenshots, per meeting |
| `%LOCALAPPDATA%\AttendFlowDesktop\tokens.dpapi` | Zoom tokens, encrypted with Windows DPAPI (current user only) |
| `%LOCALAPPDATA%\AttendFlowDesktop\logs\app.log` | Diagnostic log (attach it to support requests) |
| `%LOCALAPPDATA%\AttendFlowDesktop\webview2\`, `window.json` | Window and browser-engine state |
| `%APPDATA%\AttendFlowDesktop\config.toml` | Optional developer config (client ID, redirect URI) |

Builds before the rename used `zoom-companion` folders. The app moves them to the new name
on first start.

## Build from source

Prerequisites: Rust (MSVC toolchain), Visual Studio 2022 Build Tools with the C++
workload, Node.js with pnpm, and the **Zoom Plugin SDK for Windows** zip from the Zoom App
Marketplace. The zip goes in `vendor\downloads\`, which is git-ignored; the SDK is never
committed. Versions and machine notes: [docs/SETUP.md](docs/SETUP.md).

```powershell
.\scripts\setup.ps1 -CheckOnly        # verify prerequisites (without -CheckOnly it installs them)
.\scripts\extract-sdk.ps1             # vendor\downloads\zoom-plugin-sdk-windows-*.zip -> vendor\zoom-plugin-sdk\
.\scripts\build.ps1                   # UI (pnpm) + cargo build --workspace + SDK runtime beside the exe
.\scripts\test.ps1                    # Rust unit tests + interop selftest
.\scripts\run.ps1 app                 # open the app window (debug build)
.\scripts\run.ps1 doctor              # environment / SDK / DLL / Zoom / sign-in checks
pwsh -NoProfile -File .\scripts\verify.ps1 [-BuildDemo] [-Connect]   # full checklist
.\scripts\package.ps1 -ClientId <public client ID> [-Msix]           # release zip / MSIX in dist\
```

UI tests: `pnpm test` and `pnpm check` in `apps\desktop-ui`. To run the UI in a browser
without Zoom, use `.\scripts\run.ps1 serve --fake --ui apps\desktop-ui\dist`. It uses demo
data in a temporary folder.

Release builds have the Marketplace public client ID built in, so users only click
**Sign in with Zoom**. For development, sign in with the Development public client ID
(setup and the hidden loopback setting: [docs/SETUP.md](docs/SETUP.md)):

```powershell
.\scripts\run.ps1 config init --client-id <Development public client ID>
.\scripts\run.ps1 auth login          # browser sign-in; same user as Zoom Workplace
.\scripts\run.ps1 connect --seconds 20
```

`attendflow-cli` commands: `app`, `serve`, `doctor`, `selftest`, `config`, `auth`,
`connect`, `participants`, `lab` (see `attendflow-cli --help`).

## Repository layout

| Path | Purpose |
|---|---|
| `crates/attendflow-cli` | Engine, local HTTP/WebSocket server, WebView2 window, developer CLI |
| `crates/attendflow-desktop` | `AttendFlowDesktop.exe`, the windowless launcher |
| `crates/attend-engine` | Attendance rules shared by live view and records |
| `crates/attend-store` | SQLite storage and event-log import |
| `crates/zoom-bridge` | FFI: `native/zc_bridge.h` C ABI, C++ adapter, safe Rust session API |
| `crates/zoom-auth` | PKCE, app-link parser, sign-in attempts, optional loopback listener, token endpoint, DPAPI store |
| `apps/desktop-ui` | Svelte UI (Live, Records, Configuration, Settings) |
| `packaging/` | Icons, Windows resources, MSIX manifest template |
| `scripts/` | Reproducible PowerShell build, test, run and package scripts |
| `tools/guest-bot` | Web-client guest participants for test meetings |
| `docs/` | Architecture, SDK notes, handoff, roadmap, publishing guide |
| `vendor/` | **git-ignored** Zoom SDK archive and extraction |

Continuing development: start with [docs/HANDOFF.md](docs/HANDOFF.md). Publishing (Zoom App
Marketplace review, Microsoft Store, website): [docs/publishing/README.md](docs/publishing/README.md).

<!-- Donation links. Fill in the Ko-fi username, drop any page that is not live yet, then remove this comment wrapper.
## Support the project

AttendFlow Desktop is free, and so is every feature. If you find it useful, you can chip in
toward the cost of developing it: [Ko-fi](https://ko-fi.com/KOFI_USERNAME) ·
[GitHub Sponsors](https://github.com/sponsors/ruoshui-git)
-->

## Security

No secrets live in the repo. The desktop app is a public OAuth client (PKCE, no client
secret). Tokens are DPAPI-encrypted, and the server binds only to 127.0.0.1. Please report
vulnerabilities privately to support@attendflow.org.
