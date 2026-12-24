#Requires -Version 5.1
<#
.SYNOPSIS
    Smoke-test the Tsuzuri installer on a real Windows runner.

.DESCRIPTION
    Runs silent install, checks installed files / Start Menu shortcut / exe
    --help / TSF COM registration, reinstalls to verify user config and
    learning.json survive an upgrade, then uninstalls and verifies the program
    and TSF registration are removed while user data is kept.
    Cleans up the current user's Tsuzuri state in the end.

    Must be run from an elevated (Administrator) PowerShell, because the
    installer registers a TSF TIP machine-wide.

.PARAMETER SetupPath
    Path to Tsuzuri-Setup-<version>.exe.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$SetupPath
)

$ErrorActionPreference = "Stop"

$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw "test-installer.ps1 must run elevated (TSF registration is machine-wide)"
}

$setup = (Resolve-Path $SetupPath).Path
$installDir = Join-Path $env:ProgramFiles "Tsuzuri"
$exe = Join-Path $installDir "tsuzuri-win.exe"
$dll = Join-Path $installDir "tsuzuri_tsf.dll"
$uninstaller = Join-Path $installDir "uninstall.exe"
$dataDir = Join-Path $env:APPDATA "tsuzuri"
$config = Join-Path $dataDir "tsuzuri.toml"
$learning = Join-Path $dataDir "learning.json"
$uninstallKey = "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri"
$startMenuLnk = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Tsuzuri.lnk"

$clsid = "{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}"
$profileGuid = "{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}"
$clsidKey = "HKLM:\SOFTWARE\Classes\CLSID\$clsid"
$inprocKey = Join-Path $clsidKey "InprocServer32"
$tipKey = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$clsid"
$languageProfileKey = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$clsid\LanguageProfile\0x00000411\$profileGuid"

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

function Assert-TsfRegistered {
    if (-not (Test-Path $clsidKey)) { throw "TSF CLSID key missing: $clsidKey" }
    if (-not (Test-Path $inprocKey)) { throw "TSF InprocServer32 key missing: $inprocKey" }
    $server = (Get-Item $inprocKey).GetValue("")
    if ($server -ne $dll) { throw "TSF InprocServer32 default value mismatch: '$server' (expected '$dll')" }
    $tm = (Get-Item $inprocKey).GetValue("ThreadingModel")
    if ($tm -ne "Apartment") { throw "TSF ThreadingModel unexpected: '$tm'" }
    if (-not (Test-Path $tipKey)) { throw "TSF TIP key missing: $tipKey" }
    if (-not (Test-Path $languageProfileKey)) { throw "TSF language profile key missing: $languageProfileKey" }
    Write-Host "TSF registered: $dll"
}

function Assert-TsfUnregistered {
    if (Test-Path $clsidKey) { throw "TSF CLSID key still present after unregister: $clsidKey" }
    if (Test-Path $tipKey) { throw "TSF TIP key still present after unregister: $tipKey" }
    Write-Host "TSF unregistered cleanly"
}

# Clean slate
Invoke-Uninstall
if (Test-Path $dataDir) { Remove-Item -Recurse -Force $dataDir }
if (Test-Path $startMenuLnk) { Remove-Item -Force $startMenuLnk }

try {
    # 1) Fresh silent install (machine-wide)
    Start-Process -FilePath $setup -ArgumentList "/S" -Wait
    Wait-Until { Test-Path $exe } "file $exe after install"
    Wait-Until { Test-Path $dll } "file $dll after install"
    Wait-Until { Test-Path $uninstaller } "uninstaller after install"
    if (-not (Test-Path $uninstallKey)) { throw "Uninstall registry key missing: $uninstallKey" }

    # 2) TSF COM DLL is registered (CLSID / InprocServer32 / TSF language profile)
    Assert-TsfRegistered

    # 3) Initial user config is created from tsuzuri.example.toml
    if (-not (Test-Path $config)) { throw "Default config was not created: $config" }
    $example = Get-Content (Join-Path $installDir "tsuzuri.example.toml") -Raw
    $actual = Get-Content $config -Raw
    if ($example -ne $actual) { throw "Default config does not match tsuzuri.example.toml" }

    # 4) Start Menu shortcut points at the exe with --config <user config>
    if (-not (Test-Path $startMenuLnk)) { throw "Start Menu shortcut missing: $startMenuLnk" }
    $shell = New-Object -ComObject WScript.Shell
    $lnk = $shell.CreateShortcut($startMenuLnk)
    if ($lnk.TargetPath -ne $exe) { throw "Shortcut target mismatch: $($lnk.TargetPath)" }
    if ($lnk.Arguments -notmatch [regex]::Escape($config)) {
        throw "Shortcut arguments do not reference the user config: $($lnk.Arguments)"
    }

    # 5) Installed exe runs
    $help = & $exe --help 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0) { throw "Installed exe --help exited with $LASTEXITCODE" }
    if ($help -notmatch "tsuzuri-win") { throw "Installed exe --help output was unexpected" }

    # 6) Upgrade (reinstall) must keep user config and learning dictionary and re-register TSF
    $userConfig = "# sentinel config`n"
    $userLearning = '{"sentinel": true}'
    Set-Content -Path $config -Value $userConfig -NoNewline -Encoding utf8
    Set-Content -Path $learning -Value $userLearning -NoNewline -Encoding utf8

    Start-Process -FilePath $setup -ArgumentList "/S" -Wait
    Wait-Until { Test-Path $exe } "file $exe after reinstall"
    if ((Get-Content $config -Raw) -ne $userConfig) { throw "Upgrade overwrote user config" }
    if ((Get-Content $learning -Raw) -ne $userLearning) { throw "Upgrade overwrote learning.json" }
    Assert-TsfRegistered

    # 7) Uninstall removes the program and TSF registration but keeps user data
    Invoke-Uninstall
    if (Test-Path $exe) { throw "Exe still present after uninstall" }
    if (Test-Path $dll) { throw "TSF DLL still present after uninstall" }
    if (Test-Path $uninstallKey) { throw "Uninstall registry key still present after uninstall" }
    if (Test-Path $startMenuLnk) { throw "Start Menu shortcut still present after uninstall" }
    Assert-TsfUnregistered
    if ((Get-Content $config -Raw) -ne $userConfig) { throw "Uninstall removed user config" }
    if ((Get-Content $learning -Raw) -ne $userLearning) { throw "Uninstall removed learning.json" }

    Write-Host "INSTALLER TEST OK: silent install, TSF registration, shortcut, upgrade preservation, uninstall (TSF unregistered; user data kept)"
}
finally {
    # Leave the runner clean
    Invoke-Uninstall
    if (Test-Path $dataDir) { Remove-Item -Recurse -Force $dataDir }
    if (Test-Path $startMenuLnk) { Remove-Item -Force $startMenuLnk }
}
