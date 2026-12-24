#Requires -Version 5.1
<#
.SYNOPSIS
    Smoke-test the Tsuzuri installer on a real Windows runner.

.DESCRIPTION
    Runs silent install, checks the installed files / Start Menu shortcut /
    exe --help, reinstalls to verify user config and learning.json survive an
    upgrade, then uninstalls and verifies the program is removed while user
    data is kept. Cleans up the current user's Tsuzuri state in the end.

.PARAMETER SetupPath
    Path to Tsuzuri-Setup-<version>.exe.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$SetupPath
)

$ErrorActionPreference = "Stop"

$setup = (Resolve-Path $SetupPath).Path
$installDir = Join-Path $env:LOCALAPPDATA "Programs\Tsuzuri"
$exe = Join-Path $installDir "tsuzuri-win.exe"
$uninstaller = Join-Path $installDir "uninstall.exe"
$dataDir = Join-Path $env:APPDATA "tsuzuri"
$config = Join-Path $dataDir "tsuzuri.toml"
$learning = Join-Path $dataDir "learning.json"
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri"
$startMenuLnk = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Tsuzuri.lnk"

function Wait-Until {
    param(
        [Parameter(Mandatory = $true)][scriptblock]$Condition,
        [Parameter(Mandatory = $true)][string]$What,
        [int]$TimeoutSeconds = 60
    )
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 500
    }
    throw "Timed out waiting for: $What"
}

function Invoke-Uninstall {
    if (Test-Path $uninstaller) {
        Start-Process -FilePath $uninstaller -ArgumentList "/S" -Wait
        Wait-Until { -not (Test-Path $installDir) } "uninstall to remove $installDir"
    }
}

# Clean slate
Invoke-Uninstall
if (Test-Path $dataDir) { Remove-Item -Recurse -Force $dataDir }
if (Test-Path $startMenuLnk) { Remove-Item -Force $startMenuLnk }

try {
    # 1) Fresh silent install (per-user, no elevation)
    Start-Process -FilePath $setup -ArgumentList "/S" -Wait
    Wait-Until { Test-Path $exe } "file $exe after install"
    Wait-Until { Test-Path $uninstaller } "uninstaller after install"
    if (-not (Test-Path $uninstallKey)) { throw "Uninstall registry key missing" }

    # 2) Initial user config is created from tsuzuri.example.toml
    if (-not (Test-Path $config)) { throw "Default config was not created: $config" }
    $example = Get-Content (Join-Path $installDir "tsuzuri.example.toml") -Raw
    $actual = Get-Content $config -Raw
    if ($example -ne $actual) { throw "Default config does not match tsuzuri.example.toml" }

    # 3) Start Menu shortcut points at the exe with --config <user config>
    if (-not (Test-Path $startMenuLnk)) { throw "Start Menu shortcut missing: $startMenuLnk" }
    $shell = New-Object -ComObject WScript.Shell
    $lnk = $shell.CreateShortcut($startMenuLnk)
    if ($lnk.TargetPath -ne $exe) { throw "Shortcut target mismatch: $($lnk.TargetPath)" }
    if ($lnk.Arguments -notmatch [regex]::Escape($config)) {
        throw "Shortcut arguments do not reference the user config: $($lnk.Arguments)"
    }

    # 4) Installed exe runs
    $help = & $exe --help 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0) { throw "Installed exe --help exited with $LASTEXITCODE" }
    if ($help -notmatch "tsuzuri-win") { throw "Installed exe --help output was unexpected" }

    # 5) Upgrade (reinstall) must keep user config and learning dictionary
    $userConfig = "# sentinel config`n"
    $userLearning = '{"sentinel": true}'
    Set-Content -Path $config -Value $userConfig -NoNewline -Encoding utf8
    Set-Content -Path $learning -Value $userLearning -NoNewline -Encoding utf8

    Start-Process -FilePath $setup -ArgumentList "/S" -Wait
    Wait-Until { Test-Path $exe } "file $exe after reinstall"
    if ((Get-Content $config -Raw) -ne $userConfig) { throw "Upgrade overwrote user config" }
    if ((Get-Content $learning -Raw) -ne $userLearning) { throw "Upgrade overwrote learning.json" }

    # 6) Uninstall removes the program but keeps user data
    Invoke-Uninstall
    if (Test-Path $exe) { throw "Exe still present after uninstall" }
    if (Test-Path $uninstallKey) { throw "Uninstall registry key still present" }
    if (Test-Path $startMenuLnk) { throw "Start Menu shortcut still present" }
    if ((Get-Content $config -Raw) -ne $userConfig) { throw "Uninstall removed user config" }
    if ((Get-Content $learning -Raw) -ne $userLearning) { throw "Uninstall removed learning.json" }

    Write-Host "INSTALLER TEST OK: silent install, shortcut, upgrade preservation, uninstall (user data kept)"
}
finally {
    # Leave the runner clean
    Invoke-Uninstall
    if (Test-Path $dataDir) { Remove-Item -Recurse -Force $dataDir }
    if (Test-Path $startMenuLnk) { Remove-Item -Force $startMenuLnk }
}
