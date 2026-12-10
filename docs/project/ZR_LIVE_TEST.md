# ZR desktop live activation

Run this on Windows from the freshly packaged repository with the deployed callback and landing pages available. Use a Zoom test account that is signed out of AttendFlow Desktop, and close other AttendFlow Desktop instances through their windows.

1. Start the ZIP launcher once to register the link type. Check the protocol values and effective configuration.

   ```powershell
   $package = Resolve-Path .\dist\AttendFlowDesktop
   $launcher = Join-Path $package 'AttendFlowDesktop.exe'
   $cli = Join-Path $package 'attendflow-cli.exe'
   Start-Process $launcher
   reg query 'HKCU\Software\Classes\org.attendflow.desktop' /s
   & $cli config show
   ```

   Check that the open command names this launcher and quotes `%1`. Check that the client ID is the Production public ID, the mode is web, and the redirect URI is `https://www.attendflow.org/desktop/oauth/callback/`.

2. In the app, click **Sign in with Zoom**. Before approving in Zoom, minimize AttendFlow Desktop and reopen the waiting sign-in.

   ```powershell
   Start-Process 'org.attendflow.desktop:/connect'
   ```

   Check that the same app window restores and the pending authorization reopens. Approve once, allow the browser to open AttendFlow Desktop or use the callback page button, and check that the app focuses and signs in.

3. While signed in, minimize the app and repeat the command. It should restore the same window. Replay a synthetic callback and check for the bilingual message that the app is no longer waiting.

   ```powershell
   Start-Process 'org.attendflow.desktop:/connect'
   Start-Process 'org.attendflow.desktop:/oauth/callback?state=example&code=example'
   ```

4. Sign out. Check that the confirmation describes signing out on this computer and keeping attendance records. If Zoom access could not be revoked, click **Open Zoom Added Apps** and check that the Marketplace opens in the system browser. Close the app, open the deployed landing page, and click **Connect with Zoom**. Allow the browser request to open AttendFlow Desktop, then complete sign-in. Check that a single app window opens and that the same app comes back to the foreground.

   ```powershell
   Start-Process 'https://www.attendflow.org/desktop/connect/'
   Get-Process attendflow-cli -ErrorAction SilentlyContinue | Select-Object Id, MainWindowTitle
   Select-String -LiteralPath "$env:LOCALAPPDATA\AttendFlowDesktop\logs\app.log" -SimpleMatch 'Zoom sign-in ('
   ```

   Check that the attempt log shows the public client ID, mode, and configured redirect. Keep browser callback queries out of test evidence.

5. For a developer CLI check, sign out and close the app, leave the ZIP registration in place, then run the command below and complete one callback. Start the desktop app again and verify that the same account is signed in.

   ```powershell
   & $cli auth login --timeout 120
   ```

6. If testing an MSIX install, use a Windows test profile without the ZIP registration. Register the unsigned layout on the Developer Mode test machine, then open the landing-page link and verify cold launch and callback there.

   ```powershell
   Add-AppxPackage -Register (Resolve-Path .\dist\msix-layout\AppxManifest.xml)
   Start-Process 'https://www.attendflow.org/desktop/connect/'
   ```
