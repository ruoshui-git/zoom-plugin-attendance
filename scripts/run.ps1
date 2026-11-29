<#
.SYNOPSIS  Builds (incl. SDK runtime sync) and runs attendflow-cli with the given arguments.
.EXAMPLE   .\scripts\run.ps1 doctor
.EXAMPLE   .\scripts\run.ps1 connect --seconds 30
#>
. "$PSScriptRoot\common.ps1"
& "$PSScriptRoot\build.ps1" *> $null
if ($LASTEXITCODE) { & "$PSScriptRoot\build.ps1"; exit 1 }
& (Join-Path $script:RepoRoot 'target\debug\attendflow-cli.exe') @args
exit $LASTEXITCODE
