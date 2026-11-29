<#
Build the portable zip and publish it as the reviewer/beta download on attendflow.org.

  .\scripts\publish-download.ps1            # build, upload, redeploy the website
  .\scripts\publish-download.ps1 -SkipBuild # upload the zip already in dist\

The website (zoom-tracker repo) is deployed by GitHub Actions, and every deploy replaces
the whole site. Its workflow copies the zips attached to the release `desktop-downloads`
of the private repo ruoshui-git/attendflow-downloads into /downloads/ before building
(see zoom-tracker dev-docs/deploying.md). This script replaces that release's zips and
starts the website deploy, so the file is served at
https://www.attendflow.org/downloads/AttendFlowDesktop-<version>-x64.zip

Needs: gh (signed in as the repo owner), and for a build the vendor SDK (see package.ps1).
#>
param(
    [switch]$SkipBuild,
    [string]$DownloadsRepo = 'ruoshui-git/attendflow-downloads',
    [string]$ReleaseTag = 'desktop-downloads',
    [string]$SiteRepo = 'ruoshui-git/zoom-tracker'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

if (-not $SkipBuild) {
    & (Join-Path $PSScriptRoot 'package.ps1')
    if ($LASTEXITCODE) { throw "package.ps1 failed ($LASTEXITCODE)" }
}

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$zip = Join-Path $root "dist\AttendFlowDesktop-$version-x64.zip"
if (-not (Test-Path $zip)) { throw "Not found: $zip (run without -SkipBuild)" }

gh release view $ReleaseTag --repo $DownloadsRepo *> $null
if ($LASTEXITCODE) {
    gh release create $ReleaseTag --repo $DownloadsRepo --title 'AttendFlow Desktop downloads' `
        --notes 'Zips served at https://www.attendflow.org/downloads/ (restored by the zoom-tracker deploy workflow).'
    if ($LASTEXITCODE) { throw 'gh release create failed' }
}
# Older zips stay (a link in a pending review may still name them); remove them with
# `gh release delete-asset desktop-downloads <file> --repo ruoshui-git/attendflow-downloads`.
gh release upload $ReleaseTag $zip --repo $DownloadsRepo --clobber
if ($LASTEXITCODE) { throw 'gh release upload failed' }

gh workflow run deploy-sites.yml --repo $SiteRepo --ref main
if ($LASTEXITCODE) { throw 'Could not start the website deploy' }
Write-Host "Uploaded $(Split-Path $zip -Leaf). Website deploy started:"
Write-Host "  gh run list --repo $SiteRepo --workflow deploy-sites.yml --limit 1"
Write-Host "Then check https://www.attendflow.org/downloads/$(Split-Path $zip -Leaf)"
