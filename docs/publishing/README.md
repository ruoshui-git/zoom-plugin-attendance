# Publishing AttendFlow Desktop: step-by-step

How real users get the app:
1. They install AttendFlow Desktop (Microsoft Store).
2. On first launch they click **Sign in with Zoom** and allow access in the browser.
3. They join meetings as usual; attendance is captured automatically.

They never have to find the app on the Zoom Marketplace. But Zoom only lets people
outside your own Zoom account complete step 2 once the Marketplace app is **published**
(the development client ID works only for your account), and Zoom's API terms (§6.1)
allow distributing the app to third parties only after it is published on the Marketplace.
So the order is: **Zoom review first, then the Microsoft Store.**

Companion documents:
- [zoom-marketplace.md](zoom-marketplace.md): every field, justification, security answer and the test plan
- [microsoft-store.md](microsoft-store.md): free signing and distribution via the Store

## Status

| Item | Status |
|---|---|
| In-app sign-in/sign-out, status banner, removal detection | done; sign-out can't revoke at Zoom (public clients are rejected), so it links to Added Apps (ZR, D-015) |
| Production **public** client ID `_up3N0AUTXmUr5u0F74umg` built in by default | done (`scripts\package.ps1`); verified 2026-12-10 against the Production tab (the confidential Client ID `rLac…` needs a secret) |
| Launcher, icon, single instance, local-server hardening, zip + MSIX packaging | done |
| Website `/desktop`, privacy `#desktop`, terms, support links; docs install/use/remove | done and deployed (2026-11-18) |
| Website + docs: both versions explained, Desktop docs section (en/zh), privacy lists camera/mic, reactions and proof screenshots | on zoom-tracker `main` (2026-11-28), **not deployed yet**: deploys automatically once the CI setup below is finished |
| zoom-tracker is public | https://github.com/ruoshui-git/zoom-tracker (cleaned history, 2026-11-28); the old private repo is `ruoshui-git/zoom-tracker-archive` (keeps the full history, review package and raw recordings) |
| Website/docs auto-deploy on push to `main`, PR previews, Zoom App deploy on push to `production` | workflows in place; done: variables `DESKTOP_DOWNLOADS_RELEASE`/`_FILES`, secret `FIREBASE_WEB_CONFIG_JS`, private repo `attendflow-downloads`. **Owner still:** `firebase init hosting:github` and the `DOWNLOADS_REPO_TOKEN` PAT (zoom-tracker `dev-docs/deploying.md`) |
| Zoom account compliance (credit card / developer form) | done (owner, for AttendFlow) |
| Microsoft Store developer account + identity verification | done (owner) |
| Support hours/SLA | same wording as AttendFlow's support page (accepted in AttendFlow's review) |
| Redirect | **changed 2026-12-10** (first review denied loopback): HTTPS callback page `/desktop/oauth/callback/` + `org.attendflow.desktop:` link; landing page `/desktop/connect/`. Milestone ZR in `docs/project/` |
| Zoom SDK license | confirmed: see step 5 |
| Public repo + GitHub security scans | done: https://github.com/ruoshui-git/zoom-plugin-attendance (history scrubbed: meeting ID replaced, author email = GitHub noreply); CodeQL default setup, Dependabot alerts + security PRs, secret scanning + push protection. CodeQL scans `main`: merge `release-prep` so the submitted code is scanned |
| Technical Design form: tech stack text, architecture diagram, SSDLC/SAST evidence, policy PDFs | done: `zoom-marketplace.md` "Technical Design form fields", files in `review/` |
| CodeQL alerts | 4 reported, all triaged and dismissed with reasons (2026-11-19); 0 open |
| Production sign-in end to end | token exchange verified by hand 2026-12-10 (public ID, HTTPS redirect, no secret); full app flow: after ZR is merged and the pages are deployed |
| SDK connection inside MSIX | **not verified yet** (owner test, step 2) |

## Your steps

### Step 1: production credentials (Marketplace > AttendFlow Desktop > Production)
- [x] *Use Public Client OAuth*: on. Justification text: `zoom-marketplace.md` section 1 (updated 2026-12-10).
- [x] OAuth redirect URL, PKCE OAuth Redirect URL and the only allow-list entry, on **both** tabs: `https://www.attendflow.org/desktop/oauth/callback/` (2026-12-10; loopback removed).
- [x] Add the app: **From your site**, Direct Landing URL `https://www.attendflow.org/desktop/connect/`.
- [x] Scope `plugin_sdk:read:connection_meta`; Features > Access > Plugin SDK enabled.

### Step 2: build and test the production package yourself
```powershell
.\scripts\package.ps1 -Msix        # production public client ID is the default
```
1. Rename `%APPDATA%\AttendFlowDesktop\config.toml` while testing: its dev `client_id`
   **overrides** the built-in ID (`dist\AttendFlowDesktop\attendflow-cli.exe config show`
   prints the ID in effect). Rename it back afterwards for development.
2. Make sure Zoom Workplace is running and signed in with your account.
3. Zip build: run `dist\AttendFlowDesktop\AttendFlowDesktop.exe` (the first start registers the
   `org.attendflow.desktop:` link for your Windows user), Sign in with Zoom, join a
   test meeting (a guest from the web client), check Live and Records, then Settings >
   Sign out of Zoom.
4. MSIX build: `Add-AppxPackage -Register .\dist\msix-layout\AppxManifest.xml`, start
   "AttendFlow Desktop" from the Start menu, repeat, then
   `Get-AppxPackage *AttendFlow* | Remove-AppxPackage`. This is the check I could not finish
   (Zoom Workplace returned `IPC_STATUS_CONNECT_TIMEOUT`, its answer when it is signed out
   or signed in as a different user).

### Step 3: website
- [x] Review/merge zoom-tracker branch `desktop-pages`; deployed.
- [x] zoom-tracker `desktop-docs-ci` merged; repo published as a new public repo.
- [ ] Finish the one-time CI setup (`dev-docs/deploying.md` in zoom-tracker): run
      `firebase init hosting:github` for `ruoshui-git/zoom-tracker` (then delete any workflow
      files it generates), and store a fine-grained PAT (Contents: read-only on
      `ruoshui-git/attendflow-downloads`) as secret `DOWNLOADS_REPO_TOKEN`. Then re-run
      **Deploy public sites** in GitHub Actions.
- [ ] Reviewer zip: the site is replaced on every deploy, so the zip no longer lives in
      `zoom-tracker\www\public\downloads\`. Run `.\scripts\publish-download.ps1`: it builds the
      zip, attaches it to the release `desktop-downloads` of the private repo
      `ruoshui-git/attendflow-downloads`, and starts the website deploy, which copies it to
      `https://www.attendflow.org/downloads/AttendFlowDesktop-<ver>-x64.zip` (same URL as before).
      Keep `desktopZipUrl` empty in `www/src/lib/desktop.ts` until approval.
- [ ] After the deploy, print https://www.attendflow.org/privacy to PDF again for the
      Technical Design upload (the `#desktop` section changed).

### Step 4: submit to Zoom
- [x] Listing, URLs, technical design, scope justification and test plan from `zoom-marketplace.md`.
- [ ] Update the text that changed on 2026-11-28 (long description, scope justification,
      data collected, tech stack, retention) and re-upload the re-exported
      `review/pdf/data-retention-and-protection-policy.pdf`.
- [ ] "Listed in other app stores": leave empty or answer "Not yet; Microsoft Store listing
      planned after Marketplace approval". Do not paste the reserved Store link: it does not
      work until the Store listing is published.
- [x] Security evidence: GitHub code scanning / Dependabot results once the repo is public
      (as you did for AttendFlow), plus `cargo audit` and `pnpm audit` output.
- [ ] Optional: 3-5 minute demo video of the test plan (unlisted link).

### Step 5: Zoom SDK license (resolved)
Zoom's API License and Terms of Use cover the client SDKs ("Zoom APIs" includes "Zoom's
Client software development kits"). Findings:
- Shipping the SDK DLLs inside the app is allowed: the prohibition on distributing "the
  Zoom APIs" has the exception "except as integrated within your Application".
- No license file, notice or attribution is required for the SDK binaries. Nothing to add.
- §6.1: distribution to third parties only after the app is **published on the Zoom App
  Marketplace** (or with Zoom's written approval). Hence Store and public download after approval.
- §7.5/§13.2: do not suggest affiliation with Zoom or use Zoom logos beyond the brand guidelines.
- The source repo never contains SDK files (`vendor/` is git-ignored), so making it public
  does not distribute the SDK.

### Step 6: Microsoft Store (after Zoom approval)
Upload the **MSIX** (not an EXE/MSI installer): see [microsoft-store.md](microsoft-store.md).
Reserve the Chinese display name `出勤助手桌面版` in Partner Center (steps in
[microsoft-store.md](microsoft-store.md), step 2): the package declares it as its zh-CN name,
and Store certification rejects a package whose display names are not reserved.
Then set `desktopStoreUrl` in `www/src/lib/desktop.ts` and redeploy.
