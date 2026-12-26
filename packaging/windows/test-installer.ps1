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
    [Parameter(Mandatory = $true)][string]$SetupPath,
    [string]$ModelSha256 = "6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04",
    [string]$ModelFileName = "zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf"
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
$llamaServer = Join-Path $installDir "llama-server.exe"
$modelsDir = Join-Path $installDir "models"
$modelFile = Join-Path $modelsDir $ModelFileName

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
    if (-not $server) { throw "TSF InprocServer32 default value is empty" }
    if (-not (Test-Path -LiteralPath $server -PathType Leaf)) { throw "TSF InprocServer32 points at a missing file: $server" }
    $tm = (Get-Item $inprocKey).GetValue("ThreadingModel")
    if ($tm -ne "Apartment") { throw "TSF ThreadingModel unexpected: '$tm'" }
    if (-not (Test-Path $tipKey)) { throw "TSF TIP key missing: $tipKey" }
    if (-not (Test-Path $languageProfileKey)) { throw "TSF language profile key missing: $languageProfileKey" }
    $registered = (Get-ItemProperty -LiteralPath "HKLM:\Software\Tsuzuri").TsfDll
    if ($registered -ne $server) { throw "HKLM\Software\Tsuzuri\TsfDll '$registered' != InprocServer32 '$server'" }
    Write-Host "TSF registered: $server"
    return $server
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
    $installProc = Start-Process -FilePath $setup -ArgumentList "/S" -PassThru -Wait
    Write-Host "installer exit code: $($installProc.ExitCode)"
    if (Test-Path $installDir) {
        Write-Host ("install dir after install:`n" + ((Get-ChildItem -LiteralPath $installDir -File | Select-Object Name, Length | Format-Table -AutoSize | Out-String)))
    } else {
        Write-Host "install dir does not exist after install"
    }
    Write-Host "config exists after install: $(Test-Path $config)"
    if (Test-Path $config) { Write-Host ("config content:`n" + (Get-Content $config -Raw)) }
    Write-Host "TSF CLSID key exists after install: $(Test-Path $clsidKey)"
    if ($installProc.ExitCode -ne 0) { throw "installer exited with $($installProc.ExitCode)" }
    Wait-Until { Test-Path $exe } "file $exe after install"
    Wait-Until { Test-Path $dll } "file $dll after install"
    Wait-Until { Test-Path $uninstaller } "uninstaller after install"
    if (-not (Test-Path $uninstallKey)) { throw "Uninstall registry key missing: $uninstallKey" }

    # 2) TSF COM DLL is registered (CLSID / InprocServer32 / TSF language profile)
    $registeredDll = Assert-TsfRegistered
    if ($registeredDll -ine $dll) { throw "Fresh install registered an unexpected TSF DLL path: $registeredDll (expected $dll)" }

    # 2b) Bundled sidecar (llama.cpp + model) and license/doc files are installed
    foreach ($f in @(
            "llama-server.exe", "llama-server-impl.dll", "llama-common.dll", "llama.dll",
            "mtmd.dll", "ggml.dll", "ggml-base.dll", "libomp.dll",
            "msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll",
            "NOTICES.txt", "MODEL_CARD.md", "LICENSE-MIT.txt", "LICENSE-APACHE.txt",
            "LICENSE-CC-BY-SA-4.0.txt", "LICENSE-llama.cpp-MIT.txt", "LICENSE-LLVM-OpenMP.txt",
            "tsuzuri.example.toml", "README.md", "README-WINDOWS.md"
        )) {
        $fp = Join-Path $installDir $f
        if (-not (Test-Path $fp -PathType Leaf)) { throw "Bundled file missing after install: $fp" }
    }
    if (-not (Get-ChildItem -LiteralPath $installDir -Filter "ggml-cpu-*.dll" | Select-Object -First 1)) {
        throw "ggml-cpu-*.dll missing after install"
    }
    if (-not (Test-Path $modelFile -PathType Leaf)) { throw "Bundled model missing: $modelFile" }
    $installedModelSize = (Get-Item -LiteralPath $modelFile).Length
    if ($installedModelSize -ne 98973216) { throw "Bundled model size unexpected: $installedModelSize" }
    $installedModelSha = (Get-FileHash -LiteralPath $modelFile -Algorithm SHA256).Hash.ToLower()
    if ($installedModelSha -ne $ModelSha256.ToLower()) { throw "Bundled model SHA-256 mismatch: $installedModelSha" }
    Write-Host "bundled sidecar installed: llama-server.exe + model ($installedModelSize bytes, sha256 OK)"

    # 2c) The bundled llama-server.exe loads its DLLs (--version exits 0)
    $verOut = & $llamaServer --version 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0) { throw "Bundled llama-server.exe --version exited with $LASTEXITCODE`n$verOut" }
    if ($verOut -notmatch "version") { throw "Bundled llama-server.exe --version output unexpected: $verOut" }
    Write-Host "llama-server --version: $($verOut.Trim())"

    # 3) Initial user config is generated and points at the bundled sidecar (not the example)
    if (-not (Test-Path $config)) { throw "Default config was not created: $config" }
    $example = Get-Content (Join-Path $installDir "tsuzuri.example.toml") -Raw
    $actual = Get-Content $config -Raw
    if ($example -eq $actual) { throw "Default config is still a copy of tsuzuri.example.toml" }
    if ($actual -notmatch '(?m)^\[engine\]') { throw "Default config has no [engine] section" }
    if ($actual -notmatch '(?m)^\[sidecar\]') { throw "Default config has no [sidecar] section" }
    if ($actual -notmatch 'model = "zenz-v3\.2-small-tsuzuri-typo"') { throw "Default config model is wrong" }
    if ($actual -notmatch 'prompt_format = "jinen_zenz"') { throw "Default config prompt_format is wrong" }
    if ($actual -notmatch 'enabled = true') { throw "Default config does not enable the sidecar" }
    if ($actual -notmatch ('binary_path = ' + [regex]::Escape("'" + $llamaServer + "'"))) {
        throw "Default config binary_path does not point at the bundled llama-server.exe"
    }
    if ($actual -notmatch ('model_path = ' + [regex]::Escape("'" + $modelFile + "'"))) {
        throw "Default config model_path does not point at the bundled model"
    }
    if ($actual -notmatch ('model_sha256 = "' + $ModelSha256.ToLower() + '"')) {
        throw "Default config model_sha256 is wrong"
    }
    if ($actual -notmatch 'port = 18080') { throw "Default config port is wrong" }
    Write-Host "default config generated for the bundled sidecar"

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

    # 7) Uninstall removes the program (incl. bundled sidecar/model) and TSF registration but keeps user data
    Invoke-Uninstall
    if (Test-Path $exe) { throw "Exe still present after uninstall" }
    if (Test-Path $dll) { throw "TSF DLL still present after uninstall" }
    if (Test-Path $llamaServer) { throw "llama-server.exe still present after uninstall" }
    if (Test-Path $modelFile) { throw "Bundled model still present after uninstall" }
    if (Test-Path $modelsDir) { throw "models directory still present after uninstall" }
    if (Test-Path $uninstallKey) { throw "Uninstall registry key still present after uninstall" }
    if (Test-Path $startMenuLnk) { throw "Start Menu shortcut still present after uninstall" }
    Assert-TsfUnregistered
    if ((Get-Content $config -Raw) -ne $userConfig) { throw "Uninstall removed user config" }
    if ((Get-Content $learning -Raw) -ne $userLearning) { throw "Uninstall removed learning.json" }

    # 8) Locked TSF DLL: simulate a TSF host (explorer.exe etc.) holding tsuzuri_tsf.dll
    #    by loading it into this process. Reinstall must register a NEW DLL file without
    #    requiring a reboot; uninstall must still unregister and remove everything it can,
    #    leaving only the locked DLL(s) pending deletion at the next reboot.
    if (-not ('TsuzuriLockTest.Native' -as [type])) {
        Add-Type -Namespace TsuzuriLockTest -Name Native -MemberDefinition @'
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr LoadLibraryW(string lpLibFileName);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr LoadLibraryExW(string lpLibFileName, IntPtr hFile, uint dwFlags);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool FreeLibrary(IntPtr hModule);
'@
    }
    $p = Start-Process -FilePath $setup -ArgumentList "/S" -PassThru -Wait
    if ($p.ExitCode -ne 0) { throw "fresh install before lock test exited with $($p.ExitCode)" }
    if (-not (Test-Path -LiteralPath $dll -PathType Leaf)) { throw "tsuzuri_tsf.dll missing before lock test" }
    $lockedPath = $dll
    # LOAD_WITH_ALTERED_SEARCH_PATH (0x8): resolve dependencies (VCRUNTIME140.dll etc.)
    # from the install directory, like the TSF loader does in explorer.exe.
    $h = [TsuzuriLockTest.Native]::LoadLibraryExW($lockedPath, [IntPtr]::Zero, 0x8)
    if ($h -eq [IntPtr]::Zero) { throw "LoadLibraryW failed for $lockedPath (error $([System.Runtime.InteropServices.Marshal]::GetLastWin32Error()))" }
    try {
        $p = Start-Process -FilePath $setup -ArgumentList "/S" -PassThru -Wait
        if ($p.ExitCode -ne 0) { throw "installer with locked TSF DLL exited with $($p.ExitCode)" }
        $newDll = Assert-TsfRegistered
        if ($newDll -ieq $lockedPath) { throw "locked TSF DLL was not replaced by a new file path (still $newDll)" }
        if (-not (Test-Path -LiteralPath $lockedPath -PathType Leaf)) { throw "locked old TSF DLL disappeared unexpectedly" }
        $oldHash = (Get-FileHash -LiteralPath $lockedPath -Algorithm SHA256).Hash.ToLower()
        $newHash = (Get-FileHash -LiteralPath $newDll -Algorithm SHA256).Hash.ToLower()
        if ($oldHash -ne $newHash) { throw "new TSF DLL hash differs from the built DLL" }
        Write-Host "locked-DLL upgrade OK: registered $newDll (old $lockedPath stays until reboot)"

        # Uninstall while the old DLL is still loaded.
        $un = Start-Process -FilePath $uninstaller -ArgumentList "/S" -PassThru -Wait
        if ($un.ExitCode -ne 0) { throw "uninstall with locked TSF DLL exited with $($un.ExitCode)" }
        Assert-TsfUnregistered
        if (Test-Path $uninstallKey) { throw "Uninstall registry key still present after locked uninstall" }
        if (Test-Path $exe) { throw "exe still present after locked uninstall" }
        if (Test-Path $modelFile) { throw "model still present after locked uninstall" }
        if (Test-Path $uninstaller) { throw "uninstall.exe still present after locked uninstall" }
        if ((Get-Content $config -Raw) -ne $userConfig) { throw "locked uninstall removed user config" }
        if ((Get-Content $learning -Raw) -ne $userLearning) { throw "locked uninstall removed learning.json" }
        $remaining = @(Get-ChildItem -LiteralPath $installDir -Recurse -File -ErrorAction SilentlyContinue)
        foreach ($r in $remaining) {
            if (($r.Name -notlike 'tsuzuri_tsf*.dll') -and ($r.Name -notmatch '^(vcruntime|msvcp|concrt)140.*\.dll$')) {
                throw "unexpected leftover after locked uninstall: $($r.FullName)"
            }
        }
        $pfro = @()
        try {
            $pfro = @((Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager' -Name 'PendingFileRenameOperations' -ErrorAction Stop).PendingFileRenameOperations)
        } catch { }
        Write-Host ("PendingFileRenameOperations: " + ($pfro -join ' | '))
        foreach ($r in $remaining) {
            $full = $r.FullName.ToLower()
            if (-not (@($pfro | ForEach-Object { ([string]$_).ToLower() }) -match [regex]::Escape($full))) {
                Write-Host "WARNING: leftover not found in PendingFileRenameOperations: $full"
            }
        }
        Write-Host ("locked-DLL uninstall OK: remaining pending-reboot file(s): " + (($remaining | ForEach-Object { $_.Name }) -join ', '))
    } finally {
        [void][TsuzuriLockTest.Native]::FreeLibrary($h)
    }
    # The locked DLL is scheduled for deletion at the next reboot; remove it now that it is unloaded
    # so the CI runner is left clean.
    if (Test-Path -LiteralPath $installDir) { Remove-Item -LiteralPath $installDir -Recurse -Force }
    if (Test-Path -LiteralPath $installDir) { throw "failed to remove install dir after lock test: $installDir" }

    Write-Host "INSTALLER TEST OK: silent install with bundled sidecar/model, default config generation, TSF registration, shortcut, upgrade preservation, uninstall, locked TSF DLL upgrade/uninstall (bundled files removed; TSF unregistered; user data kept)"
}
finally {
    # Leave the runner clean
    Invoke-Uninstall
    if (Test-Path $dataDir) { Remove-Item -Recurse -Force $dataDir }
    if (Test-Path $startMenuLnk) { Remove-Item -Force $startMenuLnk }
}
