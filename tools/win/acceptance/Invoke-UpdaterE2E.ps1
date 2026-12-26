#Requires -Version 5.1
<#
.SYNOPSIS
  Tsuzuri 自動アップデート E2E テスト（T-12）。

.DESCRIPTION
  旧版（テスト用にビルドした updater 入り）をサイレントインストールし、ローカル HTTP
  サーバに置いた署名付き latest.json を参照させて、アプリの updater で新版へ自己更新
  できることを Windows 実機で確認する。

  1. 旧版インストーラを /S でインストールし、生成設定に [update]（manifest_url /
     public_key_override / auto_check / auto_apply）を追記する
  2. テスト用 Ed25519 鍵で署名した latest.json + latest.json.sig を生成し、ローカル
     HTTP サーバで配信する
  3. 既定（auto_check=true / auto_apply=false）: 起動後のバックグラウンド確認で新版が
     見つかるが自動適用されない（インストール版は旧版のまま）
  4. トレイメニューの「vX.Y.Z に更新...」（WM_COMMAND 1006）で手動適用:
     署名・SHA-256 検証、ヘルパー経由の /S インストール、新版の起動を確認
  5. 更新後も %APPDATA%\tsuzuri\tsuzuri.toml と learning.json が保持されていること、
     TSF 経由で実モデル変換（nihongo→日本語、ashita→明日）できることを確認
  6. ロールバック drill: 壊したインストーラ（exit 1）を新版として署名・配信し、
     更新失敗時に旧版（直前の版）へ戻ること、エラーダイアログが出ることを確認
  7. 可能なら auto_apply=true で自動適用されることも確認

  PowerShell 5.1（powershell.exe -STA -File）、管理者権限、対話デスクトップ。
  テスト用の鍵・マニフェストは使い捨てで、本番の署名鍵は使わない。
  結果: OutDir\results.json / results.csv / report.md / diagnostics.txt / *.png / *.log
#>
param(
    [Parameter(Mandatory = $true)][string]$OldSetupPath,
    [Parameter(Mandatory = $true)][string]$NewSetupPath,
    [Parameter(Mandatory = $true)][string]$BrokenSetupPath,
    [Parameter(Mandatory = $true)][string]$OldVersion,
    [Parameter(Mandatory = $true)][string]$NewVersion,
    [Parameter(Mandatory = $true)][string]$BrokenVersion,
    [Parameter(Mandatory = $true)][string]$NewExeSha256,
    [Parameter(Mandatory = $true)][string]$NewTsfSha256,
    [Parameter(Mandatory = $true)][string]$KeyPemPath,
    [string]$OutDir = '',
    [int]$Port = 18081,
    [switch]$SkipAutoApply,
    [switch]$SkipBroken
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }

if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot 'results-updater' }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$script:OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$script:OldSetup = (Resolve-Path -LiteralPath $OldSetupPath).Path
$script:NewSetup = (Resolve-Path -LiteralPath $NewSetupPath).Path
$script:BrokenSetup = (Resolve-Path -LiteralPath $BrokenSetupPath).Path
$script:KeyPem = $KeyPemPath
$script:Signer = Join-Path $PSScriptRoot 'updater_e2e_sign.py'
$script:InstallDir = Join-Path $env:ProgramFiles 'Tsuzuri'
$script:Exe = Join-Path $script:InstallDir 'tsuzuri-win.exe'
$script:TsfDll = Join-Path $script:InstallDir 'tsuzuri_tsf.dll'
$script:Uninstaller = Join-Path $script:InstallDir 'uninstall.exe'
$script:ConfigPath = Join-Path $env:APPDATA 'tsuzuri\tsuzuri.toml'
$script:LearningPath = Join-Path $env:APPDATA 'tsuzuri\learning.json'
$script:CLSID = '{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}'
$script:PROFILE_GUID = '{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}'
$script:TIP = "0411:$($script:CLSID)$($script:PROFILE_GUID)"
$script:BaseUrl = "http://127.0.0.1:$Port"
$script:NewManifestUrl = "$($script:BaseUrl)/update-new/latest.json"
$script:BrokenManifestUrl = "$($script:BaseUrl)/update-broken/latest.json"
$script:ServeDir = Join-Path $script:OutDir 'serve'
$script:HttpProc = $null

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$cs = @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public class T12Native
{
    public const uint INPUT_KEYBOARD = 1;
    public const uint KEYEVENTF_KEYUP = 0x0002;

    [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] public struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] public struct HARDWAREINPUT { public uint uMsg; public ushort wParamL; public ushort wParamH; }
    [StructLayout(LayoutKind.Explicit)] public struct InputUnion { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; [FieldOffset(0)] public HARDWAREINPUT hi; }
    [StructLayout(LayoutKind.Sequential)] public struct INPUT { public uint type; public InputUnion U; }

    [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint n, INPUT[] inputs, int size);
    [DllImport("user32.dll")] public static extern short VkKeyScan(char ch);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);

    public delegate bool EnumWindowsProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc cb, IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr p, EnumWindowsProc cb, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, StringBuilder l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);

    public static INPUT Vk(ushort vk, bool up)
    {
        INPUT i = new INPUT();
        i.type = INPUT_KEYBOARD;
        i.U.ki.wVk = vk;
        i.U.ki.wScan = 0;
        i.U.ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
        i.U.ki.dwExtraInfo = IntPtr.Zero;
        return i;
    }

    public static string ClassOf(IntPtr h) { var sb = new StringBuilder(256); GetClassName(h, sb, sb.Capacity); return sb.ToString(); }
    public static string TitleOf(IntPtr h) { var sb = new StringBuilder(512); GetWindowText(h, sb, sb.Capacity); return sb.ToString(); }

    public static IntPtr FindTopWindow(uint pid, string className, string titleContains)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr h, IntPtr l) {
            if (pid != 0) { uint wpid; GetWindowThreadProcessId(h, out wpid); if (wpid != pid) return true; }
            if (!string.IsNullOrEmpty(className) && ClassOf(h) != className) return true;
            if (!string.IsNullOrEmpty(titleContains) && TitleOf(h).IndexOf(titleContains, StringComparison.Ordinal) < 0) return true;
            found = h; return false;
        }, IntPtr.Zero);
        return found;
    }

    public static string GetEditText(IntPtr parent)
    {
        string found = "";
        EnumChildWindows(parent, delegate(IntPtr h, IntPtr l) {
            string c = ClassOf(h);
            if (c.IndexOf("Edit", StringComparison.OrdinalIgnoreCase) >= 0 || c.IndexOf("Rich", StringComparison.OrdinalIgnoreCase) >= 0) {
                var sb = new StringBuilder(16384);
                SendMessage(h, 0x000D, (IntPtr)16384, sb);
                found = sb.ToString();
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static string DialogTexts(IntPtr dlg)
    {
        var parts = new List<string>();
        EnumChildWindows(dlg, delegate(IntPtr h, IntPtr l) {
            string c = ClassOf(h);
            if (c == "Static" || c == "Button") {
                var sb = new StringBuilder(4096);
                SendMessage(h, 0x000D, (IntPtr)4096, sb);
                parts.Add(c + ":" + sb.ToString());
            }
            return true;
        }, IntPtr.Zero);
        return string.Join(" ;; ", parts.ToArray());
    }

    public static bool ClickDialogButton(IntPtr dlg)
    {
        IntPtr target = IntPtr.Zero;
        EnumChildWindows(dlg, delegate(IntPtr h, IntPtr l) {
            if (ClassOf(h) == "Button" && target == IntPtr.Zero) {
                string t = TitleOf(h);
                if (t == "OK" || t == "&OK" || t == "OK " || t.IndexOf("OK") >= 0) target = h;
            }
            return true;
        }, IntPtr.Zero);
        if (target == IntPtr.Zero) return false;
        PostMessage(target, 0x00F5, IntPtr.Zero, IntPtr.Zero); // BM_CLICK
        return true;
    }

    public static bool PostCommand(IntPtr h, int id) { return PostMessage(h, 0x0111, (IntPtr)id, IntPtr.Zero); }
    public static bool PostTrayRightClick(IntPtr trayHwnd) { return PostMessage(trayHwnd, 0x8000 + 101, IntPtr.Zero, (IntPtr)0x0205); }

    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool GetExitCodeProcess(IntPtr h, out uint code);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
    public static IntPtr OpenProcessHandle(uint pid) { return OpenProcess(0x1000, false, pid); }
    public static int ProcessExitCode(IntPtr h) { if (h == IntPtr.Zero) return -1; uint c; return GetExitCodeProcess(h, out c) ? unchecked((int)c) : -1; }
    public static void CloseProcessHandle(IntPtr h) { if (h != IntPtr.Zero) CloseHandle(h); }
}
'@
if (-not ('T12Native' -as [type])) { Add-Type -TypeDefinition $cs -Language CSharp }
$script:InputSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][T12Native+INPUT])

# ---------------------------------------------------------------------------
# ヘルパー
# ---------------------------------------------------------------------------

$script:Diag = New-Object System.Collections.Generic.List[string]
$script:Results = New-Object System.Collections.Generic.List[object]

function Diag { param([string]$Msg) $script:Diag.Add($Msg); Write-Host ("[diag] " + $Msg) }

function Add-Case {
    param([string]$Id, [string]$Case, [string]$Status, [string]$Expected = '', [string]$Actual = '', [string]$Detail = '')
    $row = [pscustomobject]@{ Timestamp = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'); Id = $Id; Case = $Case; Status = $Status; Expected = $Expected; Actual = $Actual; Detail = $Detail }
    $script:Results.Add($row)
    $color = 'Gray'; if ($Status -eq 'PASS') { $color = 'Green' } elseif ($Status -eq 'FAIL') { $color = 'Red' }
    Write-Host ("[{0}] {1} {2}" -f $Status, $Id, $Case) -ForegroundColor $color
    if ($Status -ne 'PASS') { Write-Host ("       expected='{0}' actual='{1}' {2}" -f $Expected, $Actual, $Detail) }
}
function Add-Check {
    param([string]$Id, [string]$Case, [bool]$Pass, [string]$Expected = '', [string]$Actual = '', [string]$Detail = '')
    $status = 'FAIL'; if ($Pass) { $status = 'PASS' }
    Add-Case -Id $Id -Case $Case -Status $status -Expected $Expected -Actual $Actual -Detail $Detail
}

function Pump-Ms {
    param([int]$Ms = 30)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $Ms) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 1 }
}
function Send-RawVk {
    param([int]$Vk, [switch]$Up)
    $arr = New-Object 'T12Native+INPUT[]' 1
    $arr[0] = [T12Native]::Vk([uint16]$Vk, [bool]$Up)
    return [int][T12Native]::SendInput(1, $arr, $script:InputSize)
}
function Send-VkTap {
    param([int]$Vk, [int[]]$Modifiers = @(), [int]$HoldMs = 30)
    foreach ($m in $Modifiers) { [void](Send-RawVk -Vk $m); Pump-Ms 20 }
    [void](Send-RawVk -Vk $Vk); Pump-Ms $HoldMs; [void](Send-RawVk -Vk $Vk -Up)
    for ($i = $Modifiers.Count - 1; $i -ge 0; $i--) { [void](Send-RawVk -Vk $Modifiers[$i] -Up); Pump-Ms 15 }
    Pump-Ms 20
}
function Send-TextVk {
    param([string]$Text)
    foreach ($ch in $Text.ToCharArray()) {
        $scan = [int][T12Native]::VkKeyScan($ch)
        if ($scan -lt 0) { continue }
        $vk = $scan -band 0xFF
        if ((($scan -shr 8) -band 1) -eq 1) { Send-VkTap -Vk $vk -Modifiers @(0x10) } else { Send-VkTap -Vk $vk }
    }
}
function Focus-Window {
    param([IntPtr]$Hwnd)
    for ($i = 1; $i -le 4; $i++) {
        [void][T12Native]::ShowWindow($Hwnd, 5); [void][T12Native]::SetForegroundWindow($Hwnd); Pump-Ms 100
        if ([T12Native]::GetForegroundWindow() -eq $Hwnd) { return $true }
        [void](Send-RawVk -Vk 0x12); Pump-Ms 20; [void](Send-RawVk -Vk 0x12 -Up); Pump-Ms 60
    }
    return $false
}
function Wait-Condition {
    param([scriptblock]$Condition, [int]$TimeoutMs = 5000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $TimeoutMs) { Pump-Ms 25; if (& $Condition) { return $true } }
    return [bool](& $Condition)
}
function Read-SharedText {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return '' }
    try {
        $fs = [System.IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite')
        try { $sr = New-Object System.IO.StreamReader($fs, [System.Text.Encoding]::UTF8); return $sr.ReadToEnd() } finally { $fs.Dispose() }
    } catch { return '' }
}
function Strip-Ansi { param([string]$Text) if ($null -eq $Text) { return '' }; return ($Text -replace '\x1b\[[0-9;]*[A-Za-z]', '') }
function Get-FileSha {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return '<missing>' }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLower()
}

function Get-RegisteredTsfDll {
    $p = ''
    try { $p = [string](Get-ItemProperty -LiteralPath 'HKLM:\Software\Tsuzuri' -ErrorAction Stop).TsfDll } catch { }
    if (-not $p) {
        try { $p = [string](Get-ItemProperty -LiteralPath "HKLM:\SOFTWARE\Classes\CLSID\$($script:CLSID)\InprocServer32" -ErrorAction Stop).'(default)' } catch { }
    }
    return $p
}

function Get-PendingRebootFiles {
    $list = @()
    try {
        $v = (Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager' -Name 'PendingFileRenameOperations' -ErrorAction Stop).PendingFileRenameOperations
        foreach ($e in @($v)) {
            if ([string]$e -match '^\*?\d*\\\?\?\\(.+)$') { $list += $Matches[1].ToLower() }
        }
    } catch { }
    return $list
}

function Get-RemainingInstallFiles {
    if (-not (Test-Path -LiteralPath $script:InstallDir)) { return @() }
    $base = $script:InstallDir.TrimEnd('\')
    return @(Get-ChildItem -LiteralPath $script:InstallDir -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object {
        $_.FullName.Substring($base.Length + 1)
    })
}
function Get-Http {
    param([string]$Url, [int]$TimeoutMs = 5000)
    try {
        $sec = [Math]::Max(1, [int][Math]::Ceiling($TimeoutMs / 1000.0))
        $resp = Invoke-WebRequest -Uri $Url -UseBasicParsing -TimeoutSec $sec
        return [pscustomobject]@{ Ok = $true; Status = [int]$resp.StatusCode; Body = [string]$resp.Content; Error = '' }
    } catch { return [pscustomobject]@{ Ok = $false; Status = -1; Body = ''; Error = $_.Exception.Message } }
}
function Save-Screenshot {
    param([string]$Name)
    try {
        $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bmp = New-Object System.Drawing.Bitmap($bounds.Width, $bounds.Height)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
        $bmp.Save((Join-Path $script:OutDir $Name), [System.Drawing.Imaging.ImageFormat]::Png)
        $g.Dispose(); $bmp.Dispose(); Diag ("screenshot saved: " + $Name)
    } catch { Diag ("screenshot failed: " + $_) }
}

function Get-InstalledVersion {
    try { return [string](Get-ItemProperty -LiteralPath 'HKLM:\Software\Tsuzuri' -ErrorAction Stop).Version } catch { return '' }
}
function Get-TrayHost {
    param([int]$ProcId, [int]$TimeoutMs = 10000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [T12Native]::FindTopWindow([uint32]$ProcId, 'TsuzuriTrayHostClass', '')
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 100
    }
    return [IntPtr]::Zero
}
function Wait-InstalledVersion {
    param([string]$Version, [int]$TimeoutSec = 120)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt $TimeoutSec) {
        if ((Get-InstalledVersion) -eq $Version) { return $true }
        Start-Sleep -Milliseconds 500
    }
    return ((Get-InstalledVersion) -eq $Version)
}
function Wait-TsuzuriProcess {
    param([int]$TimeoutSec = 60, [int]$ExcludePid = 0)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt $TimeoutSec) {
        $ps = @(Get-Process -Name 'tsuzuri-win' -ErrorAction SilentlyContinue | Where-Object { $_.Id -ne $ExcludePid })
        if ($ps.Count -gt 0) { return $ps[0] }
        Start-Sleep -Milliseconds 300
    }
    return $null
}
function Set-UpdateConfig {
    param([bool]$AutoCheck, [bool]$AutoApply, [string]$ManifestUrl, [string]$PubKeyB64)
    $lines = @(Get-Content -LiteralPath $script:ConfigPath -Encoding UTF8)
    $out = New-Object System.Collections.Generic.List[string]
    $inUpdate = $false
    foreach ($l in $lines) {
        if ($l -match '^\s*\[([^\]]+)\]\s*$') { $inUpdate = ($Matches[1].Trim() -eq 'update') }
        if (-not $inUpdate) { $out.Add($l) }
    }
    $out.Add('')
    $out.Add('[update]')
    $out.Add('auto_check = ' + $(if ($AutoCheck) { 'true' } else { 'false' }))
    $out.Add('auto_apply = ' + $(if ($AutoApply) { 'true' } else { 'false' }))
    $out.Add('manifest_url = "' + $ManifestUrl + '"')
    $out.Add('check_interval_hours = 24')
    $out.Add('public_key_override = "' + $PubKeyB64 + '"')
    [System.IO.File]::WriteAllText($script:ConfigPath, ($out -join "`r`n") + "`r`n", (New-Object System.Text.UTF8Encoding($false)))
}
function Start-TsuzuriApp {
    param([string]$Tag)
    $outLog = Join-Path $script:OutDir ("app-" + $Tag + ".stdout.log")
    $errLog = Join-Path $script:OutDir ("app-" + $Tag + ".stderr.log")
    Remove-Item -LiteralPath $outLog, $errLog -ErrorAction SilentlyContinue
    $p = Start-Process -FilePath $script:Exe -RedirectStandardOutput $outLog -RedirectStandardError $errLog -PassThru -WindowStyle Hidden
    $tray = Get-TrayHost -ProcId $p.Id -TimeoutMs 15000
    return [pscustomobject]@{ Proc = $p; Tray = $tray; OutLog = $outLog; ErrLog = $errLog }
}
function Wait-UpdateAvailableInLog {
    param([string]$OutLog, [string]$Version, [int]$TimeoutMs = 30000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $t = Strip-Ansi (Read-SharedText -Path $OutLog)
        if (($t -match 'new verified Tsuzuri update available') -and ($t -match [regex]::Escape('new_version=' + $Version))) { return $true }
        Start-Sleep -Milliseconds 300
    }
    return $false
}
function Dismiss-Dialog {
    param([IntPtr]$Dlg)
    if ($Dlg -eq [IntPtr]::Zero) { return $false }
    $texts = [T12Native]::DialogTexts($Dlg)
    Diag ("dialog text: " + $texts)
    [void][T12Native]::ClickDialogButton($Dlg)
    Start-Sleep -Milliseconds 600
    return $true
}
function Find-Dialog {
    param([string]$TitleContains, [int]$TimeoutMs = 8000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [T12Native]::FindTopWindow(0, '#32770', $TitleContains)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 200
    }
    return [IntPtr]::Zero
}
function Stop-App {
    param($App)
    try { if ($App -and $App.Proc -and -not $App.Proc.HasExited) { Stop-Process -Id $App.Proc.Id -Force -ErrorAction SilentlyContinue } } catch { }
}
function Stop-TsuzuriAll {
    Get-Process -Name 'tsuzuri-win', 'tsuzuri-update-helper', 'llama-server' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
}

# ---------------------------------------------------------------------------
# 環境・前提
# ---------------------------------------------------------------------------

Diag ("time=" + (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'))
$idn = [Security.Principal.WindowsIdentity]::GetCurrent()
$prin = New-Object Security.Principal.WindowsPrincipal($idn)
Diag ("user=" + $idn.Name + " admin=" + $prin.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) +
    " ps=" + $PSVersionTable.PSVersion + " session=" + (Get-Process -Id $PID).SessionId + " interactive=" + [Environment]::UserInteractive)
Diag ("old=" + $script:OldSetup + " new=" + $script:NewSetup + " broken=" + $script:BrokenSetup)
Diag ("oldVersion=" + $OldVersion + " newVersion=" + $NewVersion + " brokenVersion=" + $BrokenVersion)
Diag ("installDir=" + $script:InstallDir + " config=" + $script:ConfigPath)

$envNames = @('TSUZURI_API_KEY', 'TSUZURI_CONFIG', 'TSUZURI_ENDPOINT', 'TSUZURI_ENTER_BEHAVIOR',
    'TSUZURI_LEARNING_ENABLED', 'TSUZURI_LEARNING_PATH', 'TSUZURI_MAX_TOKENS', 'TSUZURI_MODEL',
    'TSUZURI_PROMPT_FORMAT', 'TSUZURI_SIDECAR_BIN', 'TSUZURI_SIDECAR_ENABLED', 'TSUZURI_SIDECAR_HOST',
    'TSUZURI_SIDECAR_MODEL_PATH', 'TSUZURI_SIDECAR_MODEL_SHA256', 'TSUZURI_SIDECAR_MODEL_URL',
    'TSUZURI_SIDECAR_PORT', 'TSUZURI_TEMPERATURE', 'TSUZURI_TIMEOUT_MS',
    'TSUZURI_TEST_ACCEPT_INJECTED', 'TSUZURI_TEST_TRACE', 'TSUZURI_TEST_TRACE_LOG')
foreach ($n in $envNames) { Remove-Item -Path ("Env:" + $n) -ErrorAction SilentlyContinue }

$existing = @(Get-Process -Name 'tsuzuri-win', 'tsuzuri-update-helper', 'llama-server' -ErrorAction SilentlyContinue)
if ($existing.Count -gt 0) {
    Diag ("既存の Tsuzuri プロセスが稼働中です: " + (($existing | ForEach-Object { $_.ProcessName + ':' + $_.Id }) -join ', '))
    Write-Host 'T-12 ABORT: existing tsuzuri/llama process is running (exit 2)'
    exit 2
}

$script:ConfigBackup = $null; $script:LearningBackup = $null; $script:OrigLangList = $null
$script:App = $null
$script:CreatedLearning = $false

try {
    Add-Check -Id 'T-12-01' -Case '前提: 旧版・新版・壊した版のインストーラ、署名ヘルパー、Python cryptography、管理者権限が揃っている' `
        -Pass ((Test-Path -LiteralPath $script:OldSetup) -and (Test-Path -LiteralPath $script:NewSetup) -and (Test-Path -LiteralPath $script:BrokenSetup) -and (Test-Path -LiteralPath $script:Signer) -and $prin.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) `
        -Expected '3 インストーラ + updater_e2e_sign.py + 管理者権限' `
        -Actual ("old=$(Test-Path $script:OldSetup) new=$(Test-Path $script:NewSetup) broken=$(Test-Path $script:BrokenSetup) signer=$(Test-Path $script:Signer) admin=$($prin.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))")

    # クリーンな状態にする
    if (Test-Path -LiteralPath $script:Uninstaller) {
        $up = Start-Process -FilePath $script:Uninstaller -ArgumentList '/S' -Wait -PassThru
        for ($k = 0; $k -lt 120; $k++) { if (-not (Test-Path -LiteralPath $script:InstallDir)) { break }; Start-Sleep -Milliseconds 500 }
    }
    if (Test-Path -LiteralPath $script:ConfigPath) {
        $script:ConfigBackup = Join-Path $env:TEMP ('tsuzuri-config-backup-t12-' + [guid]::NewGuid().ToString('N') + '.toml')
        Copy-Item -LiteralPath $script:ConfigPath -Destination $script:ConfigBackup -Force
        Remove-Item -LiteralPath $script:ConfigPath -Force
    }
    if (Test-Path -LiteralPath $script:LearningPath) {
        $script:LearningBackup = Join-Path $env:TEMP ('tsuzuri-learning-backup-t12-' + [guid]::NewGuid().ToString('N') + '.json')
        Copy-Item -LiteralPath $script:LearningPath -Destination $script:LearningBackup -Force
        Remove-Item -LiteralPath $script:LearningPath -Force
    }

    # 署名マニフェストの準備（ローカル HTTP サーバで配信）
    New-Item -ItemType Directory -Path (Join-Path $script:ServeDir 'update-new') -Force | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $script:ServeDir 'update-broken') -Force | Out-Null
    Copy-Item -LiteralPath $script:NewSetup -Destination (Join-Path $script:ServeDir ('Tsuzuri-Setup-' + $NewVersion + '.exe')) -Force
    Copy-Item -LiteralPath $script:BrokenSetup -Destination (Join-Path $script:ServeDir ('Tsuzuri-Setup-' + $BrokenVersion + '.exe')) -Force
    $pubKeyFile = Join-Path $script:OutDir 'test-public-key.b64'
    & python $script:Signer keygen --private-key $script:KeyPem --public-key-out $pubKeyFile 2>&1 | ForEach-Object { Diag ("signer: " + $_) }
    $pubKeyB64 = (Get-Content -LiteralPath $pubKeyFile -Raw).Trim()
    $newUrl = "$($script:BaseUrl)/Tsuzuri-Setup-$NewVersion.exe"
    $brokenUrl = "$($script:BaseUrl)/Tsuzuri-Setup-$BrokenVersion.exe"
    & python $script:Signer manifest --key $script:KeyPem --version $NewVersion --url $newUrl --installer (Join-Path $script:ServeDir ('Tsuzuri-Setup-' + $NewVersion + '.exe')) --out-dir (Join-Path $script:ServeDir 'update-new') --notes ("T-12 test release " + $NewVersion) 2>&1 | ForEach-Object { Diag ("signer: " + $_) }
    & python $script:Signer manifest --key $script:KeyPem --version $BrokenVersion --url $brokenUrl --installer (Join-Path $script:ServeDir ('Tsuzuri-Setup-' + $BrokenVersion + '.exe')) --out-dir (Join-Path $script:ServeDir 'update-broken') --notes ("T-12 broken test release " + $BrokenVersion) 2>&1 | ForEach-Object { Diag ("signer: " + $_) }
    $script:HttpProc = Start-Process -FilePath 'python' -ArgumentList @('-m', 'http.server', "$Port", '--bind', '127.0.0.1', '--directory', $script:ServeDir) -PassThru -WindowStyle Hidden
    $httpOk = $false
    for ($k = 0; $k -lt 30; $k++) {
        $h = Get-Http -Url $script:NewManifestUrl -TimeoutMs 1000
        if ($h.Ok -and $h.Status -eq 200) { $httpOk = $true; break }
        Start-Sleep -Milliseconds 300
    }
    $sigOk = $false
    if ($httpOk) { $h2 = Get-Http -Url ($script:NewManifestUrl + '.sig') -TimeoutMs 2000; $sigOk = ($h2.Ok -and $h2.Status -eq 200) }
    Diag ("http server ok=$httpOk sigOk=$sigOk pubKey=" + $pubKeyB64.Substring(0, [Math]::Min(8, $pubKeyB64.Length)) + "...")
    Add-Check -Id 'T-12-02' -Case 'テスト用 Ed25519 鍵で署名した latest.json / latest.json.sig をローカル HTTP サーバで配信できる' `
        -Pass ($httpOk -and $sigOk) -Expected 'manifest と .sig が HTTP 200' -Actual ("httpOk=$httpOk sigOk=$sigOk url=" + $script:NewManifestUrl)

    # 旧版インストール
    $inst = Start-Process -FilePath $script:OldSetup -ArgumentList '/S' -Wait -PassThru
    $oldVer = Get-InstalledVersion
    Add-Check -Id 'T-12-03' -Case '旧版インストーラを /S でインストールすると旧版が入る（tsuzuri.toml 生成）' `
        -Pass (($inst.ExitCode -eq 0) -and ($oldVer -eq $OldVersion) -and (Test-Path -LiteralPath $script:ConfigPath)) `
        -Expected ("exit 0 / installed version " + $OldVersion + " / config 生成") `
        -Actual ("exit=" + $inst.ExitCode + " version=[$oldVer] config=$(Test-Path $script:ConfigPath)")

    # [update] 設定を追記（既定: auto_check=true, auto_apply=false）
    Set-UpdateConfig -AutoCheck $true -AutoApply $false -ManifestUrl $script:NewManifestUrl -PubKeyB64 $pubKeyB64
    $cfgHashBefore = Get-FileSha -Path $script:ConfigPath
    Diag ("config sha before=" + $cfgHashBefore)

    # 旧版アプリ起動 → 既定（確認のみ）→ TSF で学習辞書を作る
    $script:App = Start-TsuzuriApp -Tag 'old'
    Diag ("old app pid=" + $script:App.Proc.Id + " tray=" + $script:App.Tray.ToInt64())
    $foundNew = Wait-UpdateAvailableInLog -OutLog $script:App.OutLog -Version $NewVersion -TimeoutMs 30000
    $verAfterCheck = Get-InstalledVersion
    $stillOld = ($verAfterCheck -eq $OldVersion) -and (-not $script:App.Proc.HasExited)
    Add-Check -Id 'T-12-04' -Case '既定（auto_check=true / auto_apply=false）: 起動後のバックグラウンド確認で新版を検出するが自動適用しない（旧版のまま）' `
        -Pass ($foundNew -and $stillOld) -Expected 'ログに new verified Tsuzuri update available / インストール版は旧版のまま・アプリ生存' `
        -Actual ("foundNew=$foundNew installed=[$verAfterCheck] alive=$(-not $script:App.Proc.HasExited)")

    # TSF プロファイルを設定して学習辞書を作る（更新前）
    try {
        $script:OrigLangList = Get-WinUserLanguageList
        $newLang = New-WinUserLanguageList ja-JP
        $newLang[0].InputMethodTips.Clear()
        $newLang[0].InputMethodTips.Add($script:TIP)
        Set-WinUserLanguageList -LanguageList $newLang -Force
        Set-WinDefaultInputMethodOverride -InputTip $script:TIP
    } catch { Diag ("language profile err: " + $_) }

    $np = $null
    try {
        $np = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\notepad.exe') -PassThru
        $swNp = [System.Diagnostics.Stopwatch]::StartNew()
        while ($np.MainWindowHandle -eq [IntPtr]::Zero -and $swNp.Elapsed.TotalSeconds -lt 12) { $np.Refresh(); Pump-Ms 150 }
        if ($np.MainWindowHandle -ne [IntPtr]::Zero) {
            [void](Focus-Window -Hwnd $np.MainWindowHandle); Pump-Ms 600
            Send-TextVk 'nihongo'; Pump-Ms 300; Send-VkTap -Vk 0x0D; Pump-Ms 900
            $oldTsf = [T12Native]::GetEditText($np.MainWindowHandle)
            Diag ("old app TSF nihongo=[" + $oldTsf + "]")
        }
    } catch { Diag ("old TSF err: " + $_) } finally {
        try { if ($np -and -not $np.HasExited) { Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue } } catch { }
        Pump-Ms 300
    }
    $learnExists = Test-Path -LiteralPath $script:LearningPath
    $learnHashBefore = Get-FileSha -Path $script:LearningPath
    Diag ("learning before update: exists=$learnExists sha=" + $learnHashBefore)
    Add-Check -Id 'T-12-05' -Case '更新前に TSF で nihongo→日本語 を確定し、学習辞書 learning.json ができる' `
        -Pass $learnExists -Expected 'learning.json 存在' -Actual ("exists=$learnExists sha=" + $learnHashBefore)

    # 手動適用（トレイ WM_COMMAND 1006）
    $tray = $script:App.Tray
    $oldPid = $script:App.Proc.Id
    [void][T12Native]::PostCommand($tray, 1006)
    $swEx = [System.Diagnostics.Stopwatch]::StartNew()
    $exited = $script:App.Proc.WaitForExit(20000)
    if (-not $exited) {
        $dlg = Find-Dialog -TitleContains 'Tsuzuri アップデート' -TimeoutMs 2000
        if ($dlg -ne [IntPtr]::Zero) { Diag ("update dialog found: " + [T12Native]::DialogTexts($dlg)); [void][T12Native]::ClickDialogButton($dlg) }
        try { Stop-Process -Id $oldPid -Force -ErrorAction SilentlyContinue } catch { }
    }
    $verNew = Wait-InstalledVersion -Version $NewVersion -TimeoutSec 120
    $newAppProc = Wait-TsuzuriProcess -TimeoutSec 30 -ExcludePid $oldPid
    $newExeSha = Get-FileSha -Path $script:Exe
    $newTsfPath = Get-RegisteredTsfDll
    $newTsfSha = if ($newTsfPath) { Get-FileSha -Path $newTsfPath } else { '<missing>' }
    $helperGone = $true
    for ($k = 0; $k -lt 50; $k++) { if (-not (Get-Process -Name 'tsuzuri-update-helper' -ErrorAction SilentlyContinue)) { $helperGone = $true; break }; $helperGone = $false; Start-Sleep -Milliseconds 200 }
    Add-Check -Id 'T-12-06' -Case 'トレイの「vX に更新...」(WM_COMMAND 1006) で署名検証・SHA-256 検証を通して新版へ自己更新し、新版が起動する' `
        -Pass ($exited -and $verNew -and ($newExeSha -eq $NewExeSha256) -and ($newTsfPath) -and (Test-Path -LiteralPath $newTsfPath) -and ($newTsfSha -eq $NewTsfSha256) -and ($null -ne $newAppProc)) `
        -Expected ("installed version " + $NewVersion + " / exe sha=" + $NewExeSha256 + " / 登録済み TSF DLL sha=" + $NewTsfSha256 + " / 新版プロセス起動") `
        -Actual ("oldExited=$exited installed=[" + (Get-InstalledVersion) + "] exeSha=$newExeSha tsfRegPath=[$newTsfPath] tsfSha=$newTsfSha newAppPid=" + $(if ($newAppProc) { $newAppProc.Id } else { 'none' }) + " helperGone=$helperGone") `
        -Detail ("elapsedSec=" + [Math]::Round($swEx.Elapsed.TotalSeconds, 1))

    $cfgHashAfter = Get-FileSha -Path $script:ConfigPath
    $learnHashAfter = Get-FileSha -Path $script:LearningPath
    Add-Check -Id 'T-12-07' -Case '更新後も %APPDATA%\tsuzuri\tsuzuri.toml と learning.json が保持されている（ハッシュ不変）' `
        -Pass (($cfgHashAfter -eq $cfgHashBefore) -and ($learnHashAfter -eq $learnHashBefore)) `
        -Expected ("config sha=" + $cfgHashBefore + " learning sha=" + $learnHashBefore + " のまま") `
        -Actual ("config=$cfgHashAfter learning=$learnHashAfter")

    # 更新後の TSF 変換（新版アプリの同梱 sidecar が 18080 で稼働中）
    $tsfOut1 = ''; $tsfOut2 = ''; $tsfErr = ''
    $np = $null
    try {
        $np = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\notepad.exe') -PassThru
        $swNp = [System.Diagnostics.Stopwatch]::StartNew()
        while ($np.MainWindowHandle -eq [IntPtr]::Zero -and $swNp.Elapsed.TotalSeconds -lt 12) { $np.Refresh(); Pump-Ms 150 }
        if ($np.MainWindowHandle -eq [IntPtr]::Zero) { throw 'notepad window not found' }
        [void](Focus-Window -Hwnd $np.MainWindowHandle); Pump-Ms 600
        Send-TextVk 'nihongo'; Pump-Ms 300; Send-VkTap -Vk 0x0D; Pump-Ms 900
        $tsfOut1 = [T12Native]::GetEditText($np.MainWindowHandle)
        Send-VkTap -Vk 0x41 -Modifiers @(0x11); Pump-Ms 100; Send-VkTap -Vk 0x2E; Pump-Ms 150
        [void](Focus-Window -Hwnd $np.MainWindowHandle); Pump-Ms 200
        Send-TextVk 'ashita'; Pump-Ms 300; Send-VkTap -Vk 0x0D; Pump-Ms 900
        $tsfOut2 = [T12Native]::GetEditText($np.MainWindowHandle)
        Save-Screenshot -Name 't12-after-update-tsf.png'
    } catch { $tsfErr = $_.Exception.Message } finally {
        try { if ($np -and -not $np.HasExited) { Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue } } catch { }
        Pump-Ms 300
    }
    Diag ("after update TSF nihongo=[" + $tsfOut1 + "] ashita=[" + $tsfOut2 + "] err=" + $tsfErr)
    Add-Check -Id 'T-12-08' -Case '更新後の新版アプリで TSF 経由の実モデル変換ができる（nihongo→日本語、ashita→明日）' `
        -Pass (($tsfOut1 -ceq '日本語') -and ($tsfOut2 -ceq '明日')) `
        -Expected 'edit=[日本語] / edit=[明日]' -Actual ("nihongo=[" + $tsfOut1 + "] ashita=[" + $tsfOut2 + "] err=" + $tsfErr)

    if (-not $SkipBroken) {
        # ロールバック drill: 壊したインストーラ（exit 1）を BrokenVersion として配信
        $newAppProc2 = Wait-TsuzuriProcess -TimeoutSec 10
        $oldPid2 = if ($newAppProc2) { $newAppProc2.Id } else { 0 }
        if ($newAppProc2) {
            $tray2 = Get-TrayHost -ProcId $oldPid2 -TimeoutMs 5000
            if ($tray2 -ne [IntPtr]::Zero) { [void][T12Native]::PostCommand($tray2, 1004) }
            [void]$newAppProc2.WaitForExit(10000)
            if (-not $newAppProc2.HasExited) { try { Stop-Process -Id $oldPid2 -Force -ErrorAction SilentlyContinue } catch { } }
        }
        Set-UpdateConfig -AutoCheck $true -AutoApply $false -ManifestUrl $script:BrokenManifestUrl -PubKeyB64 $pubKeyB64
        $cfgHashBeforeRb = Get-FileSha -Path $script:ConfigPath
        $learnHashBeforeRb = Get-FileSha -Path $script:LearningPath
        $script:App = Start-TsuzuriApp -Tag 'rollback'
        $oldPid3 = $script:App.Proc.Id
        $foundBroken = Wait-UpdateAvailableInLog -OutLog $script:App.OutLog -Version $BrokenVersion -TimeoutMs 30000
        Diag ("rollback phase: foundBroken=$foundBroken pid=$oldPid3")
        [void][T12Native]::PostCommand($script:App.Tray, 1006)
        $exited3 = $script:App.Proc.WaitForExit(20000)
        $rbDlg = Find-Dialog -TitleContains 'ロールバック' -TimeoutMs 60000
        $rbDlgText = ''
        if ($rbDlg -ne [IntPtr]::Zero) {
            $rbDlgText = [T12Native]::DialogTexts($rbDlg)
            Diag ("rollback dialog: " + $rbDlgText)
            Save-Screenshot -Name 't12-rollback-dialog.png'
            [void][T12Native]::ClickDialogButton($rbDlg)
        }
        # helper の終了を待つ
        for ($k = 0; $k -lt 100; $k++) { if (-not (Get-Process -Name 'tsuzuri-update-helper' -ErrorAction SilentlyContinue)) { break }; Start-Sleep -Milliseconds 200 }
        $rbVer = Get-InstalledVersion
        $rbExeSha = Get-FileSha -Path $script:Exe
        $rbTsfPath = Get-RegisteredTsfDll
        $rbTsfSha = if ($rbTsfPath) { Get-FileSha -Path $rbTsfPath } else { '<missing>' }
        $rbApp = Wait-TsuzuriProcess -TimeoutSec 30 -ExcludePid $oldPid3
        $cfgHashAfterRb = Get-FileSha -Path $script:ConfigPath
        $learnHashAfterRb = Get-FileSha -Path $script:LearningPath
        $rbOk = ($foundBroken -and $exited3 -and ($rbDlg -ne [IntPtr]::Zero) -and ($rbDlgText -match 'ロールバック') -and ($rbVer -eq $NewVersion) -and ($rbExeSha -eq $NewExeSha256) -and ($rbTsfPath) -and (Test-Path -LiteralPath $rbTsfPath) -and ($rbTsfSha -eq $NewTsfSha256) -and ($null -ne $rbApp) -and ($cfgHashAfterRb -eq $cfgHashBeforeRb) -and ($learnHashAfterRb -eq $learnHashBeforeRb))
        Add-Check -Id 'T-12-09' -Case 'ロールバック drill: 壊した新版（exit 1）の適用に失敗すると旧版（直前の版）へ戻り、エラーダイアログが出て、設定・学習辞書は保持される' `
            -Pass $rbOk `
            -Expected ("インストール版 " + $NewVersion + " のまま / exe sha=" + $NewExeSha256 + " / アプリ再起動 / config・learning 不変 / 「ロールバック」ダイアログ") `
            -Actual ("foundBroken=$foundBroken appExited=$exited3 dialog=$($rbDlg -ne [IntPtr]::Zero) installed=[$rbVer] exeSha=$rbExeSha tsfRegPath=[$rbTsfPath] tsfSha=$rbTsfSha appRunning=$($null -ne $rbApp) cfgSame=$($cfgHashAfterRb -eq $cfgHashBeforeRb) learnSame=$($learnHashAfterRb -eq $learnHashBeforeRb)") `
            -Detail ("dialogText=[" + $rbDlgText + "]")
        # ロールバック後のアプリを止める
        if ($rbApp) {
            $tray3 = Get-TrayHost -ProcId $rbApp.Id -TimeoutMs 5000
            if ($tray3 -ne [IntPtr]::Zero) { [void][T12Native]::PostCommand($tray3, 1004); [void]$rbApp.WaitForExit(10000) }
            if (-not $rbApp.HasExited) { try { Stop-Process -Id $rbApp.Id -Force -ErrorAction SilentlyContinue } catch { } }
        }
    } else {
        Add-Case -Id 'T-12-09' -Case 'ロールバック drill' -Status 'SKIP' -Detail '-SkipBroken'
    }

    if (-not $SkipAutoApply) {
        # auto_apply=true の確認: 旧版を入れ直して config は保持、[update] を auto_apply=true / new manifest に設定
        $inst2 = Start-Process -FilePath $script:OldSetup -ArgumentList '/S' -Wait -PassThru
        $verOld2 = Get-InstalledVersion
        Set-UpdateConfig -AutoCheck $true -AutoApply $true -ManifestUrl $script:NewManifestUrl -PubKeyB64 $pubKeyB64
        $script:App = Start-TsuzuriApp -Tag 'autoapply'
        $autoPid = $script:App.Proc.Id
        $autoNew = Wait-InstalledVersion -Version $NewVersion -TimeoutSec 120
        $autoApp = Wait-TsuzuriProcess -TimeoutSec 30 -ExcludePid $autoPid
        Add-Check -Id 'T-12-10' -Case 'auto_apply=true: 起動後の自動確認で新版を検出し、手動操作なしで自動適用される' `
            -Pass (($inst2.ExitCode -eq 0) -and ($verOld2 -eq $OldVersion) -and $autoNew -and ($null -ne $autoApp)) `
            -Expected ('旧版 ' + $OldVersion + ' を入れて auto_apply=true で起動 → 自動で ' + $NewVersion + ' になる') `
            -Actual ("reinstallExit=" + $inst2.ExitCode + " verBefore=[$verOld2] installedAfter=[" + (Get-InstalledVersion) + "] newAppPid=" + $(if ($autoApp) { $autoApp.Id } else { 'none' }))
        if ($autoApp) {
            $tray4 = Get-TrayHost -ProcId $autoApp.Id -TimeoutMs 5000
            if ($tray4 -ne [IntPtr]::Zero) { [void][T12Native]::PostCommand($tray4, 1004); [void]$autoApp.WaitForExit(10000) }
            if (-not $autoApp.HasExited) { try { Stop-Process -Id $autoApp.Id -Force -ErrorAction SilentlyContinue } catch { } }
        }
    } else {
        Add-Case -Id 'T-12-10' -Case 'auto_apply=true の自動適用' -Status 'SKIP' -Detail '-SkipAutoApply'
    }
} finally {
    try { if ($script:HttpProc -and -not $script:HttpProc.HasExited) { Stop-Process -Id $script:HttpProc.Id -Force -ErrorAction SilentlyContinue } } catch { }
    try { Stop-TsuzuriAll } catch { }
    try { if ($script:OrigLangList) { Set-WinUserLanguageList -LanguageList $script:OrigLangList -Force } } catch { }
    try { Set-WinDefaultInputMethodOverride -InputTip '' } catch { }
    try {
        if (Test-Path -LiteralPath $script:Uninstaller) {
            $null = Start-Process -FilePath $script:Uninstaller -ArgumentList '/S' -Wait -PassThru
            for ($k = 0; $k -lt 120; $k++) { if (-not (Test-Path -LiteralPath $script:InstallDir)) { break }; Start-Sleep -Milliseconds 500 }
        }
    } catch { Diag ("finally uninstall err: " + $_) }
    try {
        if (Test-Path -LiteralPath $script:ConfigPath) { Remove-Item -LiteralPath $script:ConfigPath -Force -ErrorAction SilentlyContinue }
        if (Test-Path -LiteralPath $script:LearningPath) { Remove-Item -LiteralPath $script:LearningPath -Force -ErrorAction SilentlyContinue }
        if ($script:ConfigBackup -and (Test-Path -LiteralPath $script:ConfigBackup)) {
            $dir = Split-Path -Parent $script:ConfigPath
            if ($dir -and -not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
            Copy-Item -LiteralPath $script:ConfigBackup -Destination $script:ConfigPath -Force
            Remove-Item -LiteralPath $script:ConfigBackup -Force -ErrorAction SilentlyContinue
        }
        if ($script:LearningBackup -and (Test-Path -LiteralPath $script:LearningBackup)) {
            $dir2 = Split-Path -Parent $script:LearningPath
            if ($dir2 -and -not (Test-Path -LiteralPath $dir2)) { New-Item -ItemType Directory -Path $dir2 -Force | Out-Null }
            Copy-Item -LiteralPath $script:LearningBackup -Destination $script:LearningPath -Force
            Remove-Item -LiteralPath $script:LearningBackup -Force -ErrorAction SilentlyContinue
        }
    } catch { Diag ("restore err: " + $_) }
}

$finalLeft = Get-RemainingInstallFiles
$finalPending = Get-PendingRebootFiles
$finalLockedPattern = '^(tsuzuri_tsf[^\\]*\.dll|vcruntime140[^\\]*\.dll|msvcp140[^\\]*\.dll|concrt140\.dll)$'
$finalUnexpected = @($finalLeft | Where-Object { ($_ -notmatch $finalLockedPattern) -and ($finalPending -notcontains (Join-Path $script:InstallDir $_).ToLower()) })
Add-Check -Id 'T-12-11' -Case '後片付け: テスト用アプリ・HTTP サーバが止まり、残存はロックされうる DLL（TSF/VC ランタイム）のみ、%APPDATA% は元に戻っている' `
    -Pass (($finalUnexpected.Count -eq 0) -and (@(Get-Process -Name 'tsuzuri-win', 'tsuzuri-update-helper', 'llama-server' -ErrorAction SilentlyContinue).Count -eq 0)) `
    -Expected '残存ファイルは tsuzuri_tsf*.dll / vcruntime140*.dll / msvcp140*.dll / concrt140.dll のみ・残存プロセスなし' `
    -Actual ("remaining=[" + ($finalLeft -join ' ; ') + "] unexpected=[" + ($finalUnexpected -join ' ; ') + "] leftoverProcs=" + @(Get-Process -Name 'tsuzuri-win', 'tsuzuri-update-helper', 'llama-server' -ErrorAction SilentlyContinue).Count)

# ---------------------------------------------------------------------------
# 出力
# ---------------------------------------------------------------------------
$failCount = 0; $skipCount = 0; $passCount = 0
foreach ($r in $script:Results) { if ($r.Status -eq 'FAIL') { $failCount++ } elseif ($r.Status -eq 'SKIP') { $skipCount++ } else { $passCount++ } }
$script:Results | Export-Csv -LiteralPath (Join-Path $script:OutDir 'results.csv') -NoTypeInformation -Encoding UTF8
[System.IO.File]::WriteAllLines((Join-Path $script:OutDir 'diagnostics.txt'), $script:Diag, (New-Object System.Text.UTF8Encoding($false)))
$meta = [pscustomobject]@{
    Timestamp = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'); OldVersion = $OldVersion; NewVersion = $NewVersion; BrokenVersion = $BrokenVersion
    Commit = $env:GITHUB_SHA
    Summary = [pscustomobject]@{ Total = $script:Results.Count; Pass = $passCount; Fail = $failCount; Skip = $skipCount }
    Results = $script:Results.ToArray()
}
[System.IO.File]::WriteAllText((Join-Path $script:OutDir 'results.json'), ($meta | ConvertTo-Json -Depth 6), (New-Object System.Text.UTF8Encoding($false)))
$md = @()
$md += '# Tsuzuri 自動アップデート E2E 結果（T-12）'
$md += ''
$md += "- 実行日時: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
$md += "- 環境: $($env:COMPUTERNAME) / user=$($env:USERNAME) / PowerShell $($PSVersionTable.PSVersion)"
$md += "- 旧版: $OldVersion / 新版: $NewVersion / 壊した版: $BrokenVersion / commit: $($env:GITHUB_SHA)"
$md += "- 合計: $($script:Results.Count) / PASS $passCount / FAIL $failCount / SKIP $skipCount"
$md += ''
$md += '| 状態 | ID | ケース | 期待 | 実際 | 詳細 |'
$md += '|---|---|---|---|---|---|'
foreach ($r in $script:Results) {
    $a = ([string]$r.Actual) -replace '\|', '\|' -replace "`r?`n", ' '
    $e = ([string]$r.Expected) -replace '\|', '\|' -replace "`r?`n", ' '
    $d = ([string]$r.Detail) -replace '\|', '\|' -replace "`r?`n", ' '
    $md += ("| {0} | {1} | {2} | {3} | {4} | {5} |" -f $r.Status, $r.Id, $r.Case, $e, $a, $d)
}
[System.IO.File]::WriteAllLines((Join-Path $script:OutDir 'report.md'), $md, (New-Object System.Text.UTF8Encoding($false)))
Write-Host ''
Write-Host ("T-12 E2E: {0} 件中 PASS {1} / FAIL {2} / SKIP {3}" -f $script:Results.Count, $passCount, $failCount, $skipCount)
if ($failCount -gt 0) { exit 1 } else { exit 0 }
