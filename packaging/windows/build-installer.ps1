#Requires -Version 5.1
<#
.SYNOPSIS
    Build the Tsuzuri Windows installer with NSIS.

.DESCRIPTION
    Requires NSIS 3.x (makensis). On GitHub's windows-latest runner NSIS is
    installed (or installed via Chocolatey) before this script is called.
    The release exe must already exist at target\release\tsuzuri-win.exe.

.PARAMETER Version
    MAJOR.MINOR.PATCH version, matching the workspace Cargo.toml version.

.PARAMETER ExePath
    Optional path to tsuzuri-win.exe. Defaults to target\release\tsuzuri-win.exe.

.PARAMETER OutDir
    Optional output directory. Defaults to <repo>\dist.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$ExePath = "",
    [string]$TsfDllPath = "",
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"

if ($Version -notmatch '^(\d+)\.(\d+)\.(\d+)$') {
    throw "Version must be MAJOR.MINOR.PATCH (got '$Version')"
}
$versionNum = "$($Matches[1]).$($Matches[2]).$($Matches[3]).0"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if (-not $ExePath) { $ExePath = Join-Path $repoRoot "target\release\tsuzuri-win.exe" }
if (-not $TsfDllPath) { $TsfDllPath = Join-Path $repoRoot "target\release\tsuzuri_tsf.dll" }
if (-not $OutDir) { $OutDir = Join-Path $repoRoot "dist" }

if (-not (Test-Path $ExePath -PathType Leaf)) {
    throw "Release exe not found: $ExePath (run 'cargo build --release -p tsuzuri-win -p tsuzuri-tsf' first)"
}
if (-not (Test-Path $TsfDllPath -PathType Leaf)) {
    throw "TSF DLL not found: $TsfDllPath (run 'cargo build --release -p tsuzuri-win -p tsuzuri-tsf' first)"
}
$ExePath = (Resolve-Path $ExePath).Path
$TsfDllPath = (Resolve-Path $TsfDllPath).Path

if (-not (Test-Path $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir | Out-Null
} else {
    if (-not (Test-Path $OutDir -PathType Container)) {
        throw "OutDir exists and is not a directory: $OutDir"
    }
}
$OutDir = (Resolve-Path $OutDir).Path

$makensis = $null
$cmd = Get-Command makensis -ErrorAction SilentlyContinue
if ($cmd) {
    $makensis = $cmd.Source
} else {
    foreach ($p in @("${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:ProgramFiles\NSIS\makensis.exe")) {
        if (Test-Path $p) { $makensis = $p; break }
    }
}
if (-not $makensis) {
    throw "makensis (NSIS 3.x) not found. Install NSIS first."
}

$nsi = Join-Path $PSScriptRoot "tsuzuri.nsi"
# NSIS の相対パス解決は Windows と Linux で癖があるため、入力はすべて絶対パスで渡す。
$defs = @(
    "/DVERSION=$Version",
    "/DVERSIONNUM=$versionNum",
    "/DAPP_EXE=$ExePath",
    "/DTSF_DLL=$TsfDllPath",
    "/DOUTDIR=$OutDir",
    "/DEXAMPLE_TOML=$(Join-Path $repoRoot 'tsuzuri.example.toml')",
    "/DREADME=$(Join-Path $repoRoot 'README.md')",
    "/DNOTICES=$(Join-Path $PSScriptRoot 'NOTICES.txt')",
    "/DREADME_WINDOWS=$(Join-Path $PSScriptRoot 'README-WINDOWS.md')"
)

Write-Host "makensis: $makensis"
Write-Host "version : $Version ($versionNum)"
Write-Host "output  : $OutDir"

& $makensis @defs $nsi
if ($LASTEXITCODE -ne 0) {
    throw "makensis failed with exit code $LASTEXITCODE"
}

$setup = Join-Path $OutDir "Tsuzuri-Setup-$Version.exe"
if (-not (Test-Path $setup -PathType Leaf)) {
    throw "Expected installer was not produced: $setup"
}
$info = Get-Item $setup
Write-Host ("Built {0} ({1:N0} bytes)" -f $info.FullName, $info.Length)
