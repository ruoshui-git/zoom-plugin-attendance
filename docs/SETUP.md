# Environment setup and versions

Recorded on 2026-11-17 on the bootstrap machine (Windows 11 Pro 10.0.26300, x64).
Everything runs natively on Windows (no WSL).

## Installed / used

| Component | Version | Notes |
|---|---|---|
| Rust (rustup) | rustc/cargo 1.100.0, `stable-x86_64-pc-windows-msvc` | pre-existing |
| Visual Studio 2022 Build Tools | 17.14.36603.0 | pre-existing, at `C:\Users\Ruoshui\Documents\Dione\bin\build_tools` (non-default path; found via vswhere) |
| MSVC toolset | v143, 14.44.35207 | pre-existing |
| Windows SDK | 10.0.26100.0 | pre-existing |
| **C++ ATL/MFC** (`Microsoft.VisualStudio.Component.VC.ATLMFC`) | 14.44 | **added during bootstrap** — required by the MFC `PSDKTest` sample |
| CMake | VS-bundled (`Common7\IDE\CommonExtensions\Microsoft\CMake`) | not needed by the build; on PATH after `. .\scripts\dev-env.ps1` |
| Git | 2.38.1 | pre-existing |
| Zoom Workplace | 7.2.5 (51704) | pre-existing, `%APPDATA%\Zoom\bin` (SDK needs >= 7.0.2) |
| **Zoom Plugin SDK for Windows** | **7.2.0.3001** | `zoom-plugin-sdk-windows-7.2.0.3001.zip`, SHA256 `C4EF8189D121658B7E21A5F08B4E536FFC9BC5759FFA3C98D9EE06B0920BA850`; `zToolSuiteIPCProxy.dll` Authenticode-signed by Zoom Communications, Inc. |

Rust crates: see `Cargo.lock` (cc 1.x, windows-sys 0.59, ureq 3, sha2 0.10,
base64 0.22, getrandom 0.3, url 2, clap 4, serde/toml).

No second Visual Studio, no vcpkg, no extra CMake, no v142 toolset were installed.

## Windows Defender Controlled Folder Access (CFA)

CFA is enabled on this machine and the Build Tools live under `Documents`.
The VS Installer was blocked (MSI error 1603, Defender event 1123) until its
executables were added as allowed apps (approved by the owner):

```powershell
Add-MpPreference -ControlledFolderAccessAllowedApplications "C:\Program Files (x86)\Microsoft Visual Studio\Installer\setup.exe"
# (+ the other .exe files in that Installer folder)
```

If cargo/MSBuild ever fail writing into a protected folder, keep the repo
outside `Documents` (it is in `C:\Users\Ruoshui\code`, which is not protected).

## Obtaining the SDK (manual, requires Marketplace login)

1. marketplace.zoom.us → Develop → Build App → **General app** (dev app, *not* AttendFlow).
2. Features → Access → **Plugin SDK** → enable → Windows → **Download**.
3. Put the unmodified zip in `vendor\downloads\` and run `.\scripts\extract-sdk.ps1`.
   It extracts to `vendor\zoom-plugin-sdk\<name>\` and writes `vendor\zoom-plugin-sdk\ACTIVE`
   (path of the `x64` tree), which `crates/zoom-bridge/build.rs` reads.
   Override with `$env:ZOOM_PLUGIN_SDK_DIR = '<...>\x64'`.

Package layout (7.2.0.3001): `arm64/ x64/ x86/` each with `export_h/ lib/ bin/`
(x64 and x86 also have `demo/PSDKTest.sln`), plus `version.txt`.

## Marketplace app configuration (dev app)

- App type: General app, user-managed.
- Scope: `plugin_sdk:read:connection_meta`.
- **Use Public Client OAuth** enabled (App Credentials). Use the tab's **Public client ID**,
  not its confidential "Client ID" (that one needs a secret and fails with `invalid_client`).
  AttendFlow Desktop's IDs: Production `_up3N0AUTXmUr5u0F74umg` (built into release
  builds), Development `Bx_BshuPT3u9Z5IQNZjSdQ`. There is no client secret anywhere.
- OAuth redirect URL, PKCE OAuth Redirect URL and the OAuth allow list:
  `https://www.attendflow.org/desktop/oauth/callback/` (the default `redirect_uri`). Zoom
  sends the code there; the page passes it to the app through the
  `org.attendflow.desktop:` link, which the launcher registers for your Windows user the first
  time `AttendFlowDesktop.exe` starts. Zoom returns only the first 5 characters of `state`;
  the app matches that prefix.
- `auth login` (CLI) uses the same page: it needs the link registered (start
  `AttendFlowDesktop.exe` once) and the app closed, because it receives the link on
  `127.0.0.1:47812`.
- **Hidden loopback setting** (development, or if the website is down): set
  `loopback_redirect_uri = "http://127.0.0.1:47811/callback"` in
  `%APPDATA%\AttendFlowDesktop\config.toml` (or `ATTENDFLOW_LOOPBACK_REDIRECT_URI`, or
  `config init --loopback-redirect <url>`). Sign-in then listens on a fresh loopback port.
  It works only with a client ID whose allow list contains that loopback URL: use a separate
  private development app, never the published one (Zoom rejects apps that list loopback).
  `config show` prints the client ID in effect, where it came from, and the mode.

## Building the official sample

`.\scripts\build-demo.ps1 [-Launch]` → MSBuild `Release|x64` with
`/p:PlatformToolset=v143` (the project targets v142/VS2019; the SDK files are not edited).
Output: `vendor\zoom-plugin-sdk\...\x64\bin\PSDKTest.exe` beside the runtime DLLs.
Run it, press **InitZMToolSuite**, paste an access token in **Token**, and leave
Domain empty (defaults to `https://zoom.us`). Press **UninitZMToolSuite** before closing.
Expected warnings: C4244 (int64→uint) and RC2182 (duplicate control id), both in sample code.
