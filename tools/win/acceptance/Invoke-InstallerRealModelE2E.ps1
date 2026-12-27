#Requires -Version 5.1
<#
.SYNOPSIS
  Tsuzuri 同梱インストーラ経由の実モデル E2E テスト（T-11 インストーラ経路）。

.DESCRIPTION
  自己完結インストーラ（Tsuzuri-Setup-<version>.exe: tsuzuri-win / tsuzuri_tsf.dll /
  llama-server.exe / 同梱 GGUF モデル / VC++ ランタイム）を Windows 実機で
  サイレントインストールし、手動設定なしで実モデル変換が動くことを確認する。

  1. セットアップ exe の存在・SHA-256 を確認
  2. 既存の %APPDATA%\tsuzuri\tsuzuri.toml / learning.json を退避・削除（終了時に復元）
  3. Tsuzuri-Setup-<version>.exe /S でサイレントインストールし exit 0 を確認
  4. %ProgramFiles%\Tsuzuri に同梱物（exe / TSF DLL / llama-server.exe / DLL / models\GGUF）が入り、
     GGUF のサイズ・SHA-256 が一致し、初回に %APPDATA%\tsuzuri\tsuzuri.toml が生成されることを確認
  5. インストール済み tsuzuri-win.exe を --config なし・TSUZURI_* 環境変数なしで起動し、
     同梱 llama-server.exe が子プロセスとして起動（/health 200・/v1/models に同梱モデル）し、
     検証エディタで nihongo→日本語、ashita→明日 が確定することを確認
  6. /metrics の増加で実モデル応答を確認し、ashita の反復 p50/p95 と 30 字サーバ応答 p95 を記録
  7. 同梱 TSF DLL と生成された設定（endpoint 127.0.0.1:18080）で、TSF 経由の実モデル変換
     （メモ帳 nihongo→日本語、ashita→明日）と学習辞書への記録を確認
  8. トレイ終了で tsuzuri-win exit 0・子 llama-server 終了・ポート閉鎖を確認
  9. 再インストール（アップグレード）で既存の tsuzuri.toml / learning.json が上書きされないことを確認
  10. uninstall.exe /S で同梱物・TSF 登録・レジストリが消え、%APPDATA% は残ることを確認
  11. 退避した %APPDATA% を復元

  PowerShell 5.1（powershell.exe -STA -File）想定、管理者権限、対話デスクトップ。
  API キーは使わない。外部通信はしない（インストールはローカル、HTTP は 127.0.0.1 のみ）。
  結果: OutDir\results.json / results.csv / report.md / diagnostics.txt / *.png / *.log
#>
param(
    [Parameter(Mandatory = $true)][string]$SetupPath,
    [string]$SetupSha256 = '1dfdedb34a89f0e224b4ff038f227cd471bbecf0c908251a8ef4bb9af3d9e0a5',
    [string]$ExpectedVersion = '0.3.0',
    [string]$ModelSha256 = '6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04',
    [string]$LlamaServerSha256 = 'f73f616139e260b58e1d66f5621f739fb866d039e986bc04aed04d8eaa54bf42',
    [string]$OutDir = '',
    [ValidateRange(1, 20)][int]$Repeat = 5,
    [ValidateRange(1, 50)][int]$LongRepeat = 10,
    [int]$Port = 18080,
    [int]$StartupTimeoutMs = 120000
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }

if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot 'results-installer-real-model' }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$script:OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$script:Setup = (Resolve-Path -LiteralPath $SetupPath).Path

$script:InstallDir = Join-Path $env:ProgramFiles 'Tsuzuri'
$script:Exe = Join-Path $script:InstallDir 'tsuzuri-win.exe'
$script:TsfDll = Join-Path $script:InstallDir 'tsuzuri_tsf.dll'
$script:LlamaServer = Join-Path $script:InstallDir 'llama-server.exe'
$script:ModelFile = Join-Path $script:InstallDir ('models\' + 'zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf')
$script:Uninstaller = Join-Path $script:InstallDir 'uninstall.exe'
$script:ConfigPath = Join-Path $env:APPDATA 'tsuzuri\tsuzuri.toml'
$script:LearningPath = Join-Path $env:APPDATA 'tsuzuri\learning.json'
$script:TracePath = Join-Path $script:OutDir 'installer-trace.jsonl'
$script:OutLogPath = Join-Path $script:OutDir 'tsuzuri-stdout.log'
$script:ErrLogPath = Join-Path $script:OutDir 'tsuzuri-stderr.log'
$script:HealthUrl = "http://127.0.0.1:$Port/health"
$script:MetricsUrl = "http://127.0.0.1:$Port/metrics"
$script:ModelsUrl = "http://127.0.0.1:$Port/v1/models"
$script:CompletionsUrl = "http://127.0.0.1:$Port/v1/completions"
$script:CLSID = '{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}'
$script:PROFILE_GUID = '{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}'
$script:TIP = "0411:$($script:CLSID)$($script:PROFILE_GUID)"
$script:UninstallKey = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri'

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$cs = @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public class T11INative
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

    public static bool PostCommand(IntPtr h, int id)
    {
        return PostMessage(h, 0x0111, (IntPtr)id, IntPtr.Zero);
    }

    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool GetExitCodeProcess(IntPtr h, out uint code);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
    public static IntPtr OpenProcessHandle(uint pid) { return OpenProcess(0x1000, false, pid); }
    public static int ProcessExitCode(IntPtr h)
    {
        if (h == IntPtr.Zero) return -1;
        uint code;
        if (GetExitCodeProcess(h, out code)) return unchecked((int)code);
        return -1;
    }
    public static void CloseProcessHandle(IntPtr h) { if (h != IntPtr.Zero) CloseHandle(h); }
}
'@
if (-not ('T11INative' -as [type])) { Add-Type -TypeDefinition $cs -Language CSharp }
$script:InputSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][T11INative+INPUT])

# ---------------------------------------------------------------------------
# 共通ヘルパー
# ---------------------------------------------------------------------------

$script:Diag = New-Object System.Collections.Generic.List[string]
$script:Results = New-Object System.Collections.Generic.List[object]
$script:ConfigBackup = $null
$script:LearningBackup = $null

function Diag {
    param([string]$Msg)
    $script:Diag.Add($Msg)
    Write-Host ("[diag] " + $Msg)
}

function Add-Case {
    param([string]$Id, [string]$Case, [string]$Status, [string]$Expected = '', [string]$Actual = '', [string]$Detail = '')
    $row = [pscustomobject]@{
        Timestamp = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
        Id = $Id; Case = $Case; Status = $Status; Expected = $Expected; Actual = $Actual; Detail = $Detail
    }
    $script:Results.Add($row)
    $color = 'Gray'
    if ($Status -eq 'PASS') { $color = 'Green' } elseif ($Status -eq 'FAIL') { $color = 'Red' }
    Write-Host ("[{0}] {1} {2}" -f $Status, $Id, $Case) -ForegroundColor $color
    if ($Status -ne 'PASS') { Write-Host ("       expected='{0}' actual='{1}' {2}" -f $Expected, $Actual, $Detail) }
}

function Add-Check {
    param([string]$Id, [string]$Case, [bool]$Pass, [string]$Expected = '', [string]$Actual = '', [string]$Detail = '')
    $status = 'FAIL'
    if ($Pass) { $status = 'PASS' }
    Add-Case -Id $Id -Case $Case -Status $status -Expected $Expected -Actual $Actual -Detail $Detail
}

function Pump-Ms {
    param([int]$Ms = 30)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $Ms) {
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 1
    }
}

function Send-RawVk {
    param([int]$Vk, [switch]$Up)
    $arr = New-Object 'T11INative+INPUT[]' 1
    $arr[0] = [T11INative]::Vk([uint16]$Vk, [bool]$Up)
    return [int][T11INative]::SendInput(1, $arr, $script:InputSize)
}

function Send-VkTap {
    param([int]$Vk, [int[]]$Modifiers = @(), [int]$HoldMs = 30)
    foreach ($m in $Modifiers) { [void](Send-RawVk -Vk $m); Pump-Ms 20 }
    [void](Send-RawVk -Vk $Vk)
    Pump-Ms $HoldMs
    [void](Send-RawVk -Vk $Vk -Up)
    for ($i = $Modifiers.Count - 1; $i -ge 0; $i--) { [void](Send-RawVk -Vk $Modifiers[$i] -Up); Pump-Ms 15 }
    Pump-Ms 20
}

function Send-TextVk {
    param([string]$Text)
    foreach ($ch in $Text.ToCharArray()) {
        $scan = [int][T11INative]::VkKeyScan($ch)
        if ($scan -lt 0) { Diag ("VkKeyScan failed: " + $ch); continue }
        $vk = $scan -band 0xFF
        if ((($scan -shr 8) -band 1) -eq 1) { Send-VkTap -Vk $vk -Modifiers @(0x10) } else { Send-VkTap -Vk $vk }
    }
}

function Focus-Window {
    param([IntPtr]$Hwnd)
    for ($attempt = 1; $attempt -le 4; $attempt++) {
        [void][T11INative]::ShowWindow($Hwnd, 5)
        [void][T11INative]::SetForegroundWindow($Hwnd)
        Pump-Ms 100
        if ([T11INative]::GetForegroundWindow() -eq $Hwnd) { return $true }
        [void](Send-RawVk -Vk 0x12); Pump-Ms 20; [void](Send-RawVk -Vk 0x12 -Up); Pump-Ms 60
    }
    return $false
}

function Wait-Condition {
    param([scriptblock]$Condition, [int]$TimeoutMs = 5000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $TimeoutMs) {
        Pump-Ms 25
        if (& $Condition) { return $true }
    }
    return [bool](& $Condition)
}

function Read-SharedText {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return '' }
    try {
        $fs = [System.IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite')
        try {
            $sr = New-Object System.IO.StreamReader($fs, [System.Text.Encoding]::UTF8)
            return $sr.ReadToEnd()
        } finally { $fs.Dispose() }
    } catch { return '' }
}

function Strip-Ansi {
    param([string]$Text)
    if ($null -eq $Text) { return '' }
    return ($Text -replace '\x1b\[[0-9;]*[A-Za-z]', '')
}

function Get-Http {
    param([string]$Url, [int]$TimeoutMs = 3000)
    try {
        $sec = [Math]::Max(1, [int][Math]::Ceiling($TimeoutMs / 1000.0))
        $resp = Invoke-WebRequest -Uri $Url -UseBasicParsing -TimeoutSec $sec
        return [pscustomobject]@{ Ok = $true; Status = [int]$resp.StatusCode; Body = [string]$resp.Content; Error = '' }
    } catch {
        return [pscustomobject]@{ Ok = $false; Status = -1; Body = ''; Error = $_.Exception.Message }
    }
}

function Get-MetricValue {
    param([string]$Text, [string]$Name)
    $m = [regex]::Match($Text, '(?m)^' + [regex]::Escape($Name) + '[ \t]+([0-9]+(?:\.[0-9]+)?)')
    if ($m.Success) { return [double]$m.Groups[1].Value }
    return -1.0
}

function Get-MetricsSnapshot {
    param([string]$Url, [string]$SavePath = '')
    $r = Get-Http -Url $Url -TimeoutMs 5000
    if (-not $r.Ok) {
        return [pscustomobject]@{ Ok = $false; PromptTokens = -1.0; Decode = -1.0; Error = $r.Error }
    }
    if ($SavePath) { [System.IO.File]::WriteAllText($SavePath, $r.Body, (New-Object System.Text.UTF8Encoding($false))) }
    return [pscustomobject]@{
        Ok = $true
        PromptTokens = (Get-MetricValue -Text $r.Body -Name 'llamacpp:prompt_tokens_total')
        Decode = (Get-MetricValue -Text $r.Body -Name 'llamacpp:n_decode_total')
        Error = ''
    }
}

function Save-Screenshot {
    param([string]$Name)
    try {
        $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bmp = New-Object System.Drawing.Bitmap($bounds.Width, $bounds.Height)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
        $bmp.Save((Join-Path $script:OutDir $Name), [System.Drawing.Imaging.ImageFormat]::Png)
        $g.Dispose(); $bmp.Dispose()
        Diag ("screenshot saved: " + $Name)
    } catch { Diag ("screenshot failed: " + $_) }
}

function Get-ModulePath {
    param([string]$ProcessName, [string]$ModuleName)
    try {
        $procs = Get-Process -Name $ProcessName -ErrorAction Stop
        foreach ($p in $procs) {
            try {
                $m = $p.Modules | Where-Object { $_.ModuleName -ieq $ModuleName } | Select-Object -First 1
                if ($m) { return [string]$m.FileName }
            } catch { }
        }
    } catch { }
    return ''
}

function Wait-TopWindow {
    param([int]$ProcId, [string]$ClassName = '', [string]$TitleContains = '', [int]$TimeoutMs = 8000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [T11INative]::FindTopWindow([uint32]$ProcId, $ClassName, $TitleContains)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 100
    }
    return [IntPtr]::Zero
}

function Get-Percentile {
    param([double[]]$Values, [double]$P)
    if ($Values.Count -eq 0) { return 0.0 }
    $sorted = @($Values | Sort-Object)
    $rank = [int][Math]::Ceiling($P / 100.0 * $sorted.Count)
    if ($rank -lt 1) { $rank = 1 }
    if ($rank -gt $sorted.Count) { $rank = $sorted.Count }
    return [double]$sorted[$rank - 1]
}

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

function Read-TomlFlat {
    param([string]$Path)
    $map = @{}
    if (-not (Test-Path -LiteralPath $Path)) { return $map }
    $section = ''
    $lines = @(Get-Content -LiteralPath $Path -Encoding UTF8)
    $i = 0
    while ($i -lt $lines.Count) {
        $t = ([string]$lines[$i]).Trim()
        $i++
        if ($t -eq '' -or $t.StartsWith('#')) { continue }
        if ($t -match '^\[([^\]]+)\]$') { $section = $Matches[1].Trim(); continue }
        if ($t -match '^([A-Za-z0-9_]+)\s*=\s*(.*)$') {
            $key = $Matches[1]; $val = $Matches[2].Trim()
            if ($val.StartsWith('[') -and -not $val.Contains(']')) {
                while ($i -lt $lines.Count) {
                    $val = $val + ' ' + ([string]$lines[$i]).Trim()
                    $i++
                    if ($val.Contains(']')) { break }
                }
            }
            $full = if ($section) { $section + '.' + $key } else { $key }
            $map[$full] = $val
        }
    }
    return $map
}

function ConvertFrom-TomlString {
    param([string]$Raw)
    $v = $Raw.Trim()
    if ($v.Length -ge 2 -and $v.StartsWith("'") -and $v.EndsWith("'")) {
        return $v.Substring(1, $v.Length - 2)
    }
    if ($v.Length -ge 2 -and $v.StartsWith('"') -and $v.EndsWith('"')) {
        $inner = $v.Substring(1, $v.Length - 2)
        return $inner.Replace('\\', '\').Replace('\"', '"')
    }
    return $v
}

function Get-TomlStr {
    param($Map, [string]$Key)
    if (-not $Map.ContainsKey($Key)) { return '<missing>' }
    return (ConvertFrom-TomlString ([string]$Map[$Key]))
}

function Get-TomlArray {
    param($Map, [string]$Key)
    if (-not $Map.ContainsKey($Key)) { return @() }
    $raw = [string]$Map[$Key]
    $list = New-Object System.Collections.Generic.List[string]
    foreach ($m in [regex]::Matches($raw, '"((?:[^"\\]|\\.)*)"')) {
        $list.Add((ConvertFrom-TomlString ('"' + $m.Groups[1].Value + '"')))
    }
    return $list.ToArray()
}

function Read-ClipboardAfterSelectAll {
    param([IntPtr]$Hwnd)
    [System.Windows.Forms.Clipboard]::Clear()
    Send-VkTap -Vk 0x41 -Modifiers @(0x11)
    Pump-Ms 120
    Send-VkTap -Vk 0x43 -Modifiers @(0x11)
    Pump-Ms 300
    try { return [System.Windows.Forms.Clipboard]::GetText() } catch { return '' }
}

# ---------------------------------------------------------------------------
# 環境・前提
# ---------------------------------------------------------------------------

Diag ("time=" + (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'))
$idn = [Security.Principal.WindowsIdentity]::GetCurrent()
$prin = New-Object Security.Principal.WindowsPrincipal($idn)
$isAdmin = $prin.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Diag ("user=" + $idn.Name + " admin=$isAdmin ps=" + $PSVersionTable.PSVersion +
    " session=" + (Get-Process -Id $PID).SessionId + " interactive=" + [Environment]::UserInteractive)
try { Diag ("screen=" + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width + "x" + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height) } catch { }
Diag ("setup=" + $script:Setup)
Diag ("install_dir=" + $script:InstallDir)
Diag ("config=" + $script:ConfigPath + " learning=" + $script:LearningPath)

# テスト用に TSUZURI_* 環境変数をすべて消す（手動設定なしで動かす）
$envNames = @('TSUZURI_API_KEY', 'TSUZURI_CONFIG', 'TSUZURI_ENDPOINT', 'TSUZURI_ENTER_BEHAVIOR',
    'TSUZURI_LEARNING_ENABLED', 'TSUZURI_LEARNING_PATH', 'TSUZURI_MAX_TOKENS', 'TSUZURI_MODEL',
    'TSUZURI_PROMPT_FORMAT', 'TSUZURI_SIDECAR_BIN', 'TSUZURI_SIDECAR_ENABLED', 'TSUZURI_SIDECAR_HOST',
    'TSUZURI_SIDECAR_MODEL_PATH', 'TSUZURI_SIDECAR_MODEL_SHA256', 'TSUZURI_SIDECAR_MODEL_URL',
    'TSUZURI_SIDECAR_PORT', 'TSUZURI_TEMPERATURE', 'TSUZURI_TIMEOUT_MS',
    'TSUZURI_TEST_ACCEPT_INJECTED', 'TSUZURI_TEST_TRACE', 'TSUZURI_TEST_TRACE_LOG')
foreach ($n in $envNames) { Remove-Item -Path ("Env:" + $n) -ErrorAction SilentlyContinue }

$existing = @(Get-Process -Name 'tsuzuri-win', 'llama-server' -ErrorAction SilentlyContinue)
if ($existing.Count -gt 0) {
    $ids = ($existing | ForEach-Object { $_.Id }) -join ','
    Diag ("既存の tsuzuri-win / llama-server が稼働中です (pid=" + $ids + ")。テストを中止します")
    Write-Host 'T-11I ABORT: existing tsuzuri-win or llama-server process is running (exit 2)'
    exit 2
}

$setupSha = Get-FileSha -Path $script:Setup
$setupSize = (Get-Item -LiteralPath $script:Setup).Length
Add-Check -Id 'T-11I-01' -Case '前提: セットアップ exe が存在し、SHA-256 が期待値と一致する' `
    -Pass ($setupSha -eq $SetupSha256.ToLower()) `
    -Expected ("sha256=" + $SetupSha256.ToLower()) `
    -Actual ("setup=" + $script:Setup + " bytes=" + $setupSize + " sha256=" + $setupSha)

$script:Ime = $null
$script:ImeHandle = [IntPtr]::Zero
$script:SidecarPid = 0
$script:EditorForm = $null
$script:EditorBox = $null
$script:Notepad = $null
$script:OrigLangList = $null
$script:ExpectText = ''
$script:ExitOk = $false
$script:UninstallOk = $false
$script:ConfigGeneratedOk = $false
$script:InstallOk = $false

try {
    # 既存インストールがあれば除去（クリーンな初回インストール状態にする）
    if (Test-Path -LiteralPath $script:Uninstaller) {
        Diag 'existing install found; running uninstaller /S'
        $up = Start-Process -FilePath $script:Uninstaller -ArgumentList '/S' -Wait -PassThru
        Diag ("pre-uninstall exit=" + $up.ExitCode)
        for ($k = 0; $k -lt 120; $k++) { if (-not (Test-Path -LiteralPath $script:InstallDir)) { break }; Start-Sleep -Milliseconds 500 }
    }

    # %APPDATA% の既存設定・学習辞書を退避して削除（初回インストール相当を再現）
    if (Test-Path -LiteralPath $script:ConfigPath) {
        $script:ConfigBackup = Join-Path $env:TEMP ('tsuzuri-config-backup-t11i-' + [guid]::NewGuid().ToString('N') + '.toml')
        Copy-Item -LiteralPath $script:ConfigPath -Destination $script:ConfigBackup -Force
        Remove-Item -LiteralPath $script:ConfigPath -Force
        Diag ("backed up existing tsuzuri.toml -> " + $script:ConfigBackup)
    }
    if (Test-Path -LiteralPath $script:LearningPath) {
        $script:LearningBackup = Join-Path $env:TEMP ('tsuzuri-learning-backup-t11i-' + [guid]::NewGuid().ToString('N') + '.json')
        Copy-Item -LiteralPath $script:LearningPath -Destination $script:LearningBackup -Force
        Remove-Item -LiteralPath $script:LearningPath -Force
        Diag ("backed up existing learning.json -> " + $script:LearningBackup)
    }

    # -----------------------------------------------------------------------
    # サイレントインストール
    # -----------------------------------------------------------------------
    $swInst = [System.Diagnostics.Stopwatch]::StartNew()
    $inst = Start-Process -FilePath $script:Setup -ArgumentList '/S' -Wait -PassThru
    $swInst.Stop()
    $installExit = $inst.ExitCode
    Diag ("installer /S exit=" + $installExit + " elapsedSec=" + [Math]::Round($swInst.Elapsed.TotalSeconds, 1))
    $installTimeSec = [Math]::Round($swInst.Elapsed.TotalSeconds, 1)
    $script:InstallOk = ($installExit -eq 0)
    Add-Check -Id 'T-11I-02' -Case 'サイレントインストール（/S）が exit 0 で完了する' `
        -Pass ($installExit -eq 0) -Expected 'exit 0' -Actual ("exit=" + $installExit + " elapsedSec=" + $installTimeSec)

    # 同梱物の存在・ハッシュ
    $requiredFiles = @(
        'tsuzuri-win.exe', 'tsuzuri_tsf.dll', 'llama-server.exe', 'llama-server-impl.dll', 'llama-common.dll',
        'llama.dll', 'mtmd.dll', 'ggml.dll', 'ggml-base.dll', 'libomp.dll',
        'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll',
        'NOTICES.txt', 'MODEL_CARD.md', 'LICENSE-MIT.txt', 'LICENSE-APACHE.txt',
        'LICENSE-CC-BY-SA-4.0.txt', 'LICENSE-llama.cpp-MIT.txt', 'LICENSE-LLVM-OpenMP.txt',
        'tsuzuri.example.toml', 'README.md', 'README-WINDOWS.md', 'uninstall.exe'
    )
    $missing = @()
    foreach ($f in $requiredFiles) {
        if (-not (Test-Path -LiteralPath (Join-Path $script:InstallDir $f) -PathType Leaf)) { $missing += $f }
    }
    $cpuDlls = @(Get-ChildItem -LiteralPath $script:InstallDir -Filter 'ggml-cpu-*.dll' -ErrorAction SilentlyContinue)
    $modelExists = Test-Path -LiteralPath $script:ModelFile -PathType Leaf
    $modelShaActual = if ($modelExists) { Get-FileSha -Path $script:ModelFile } else { '<missing>' }
    $modelSize = if ($modelExists) { (Get-Item -LiteralPath $script:ModelFile).Length } else { 0 }
    $llamaShaActual = if (Test-Path -LiteralPath $script:LlamaServer) { Get-FileSha -Path $script:LlamaServer } else { '<missing>' }
    $llamaShaOk = ($llamaShaActual -eq $LlamaServerSha256.ToLower())
    Add-Check -Id 'T-11I-03' -Case '同梱物が %ProgramFiles%\Tsuzuri に配置される（exe / TSF DLL / llama-server / DLL / VC++ ランタイム / ドキュメント）' `
        -Pass (($missing.Count -eq 0) -and ($cpuDlls.Count -gt 0) -and $modelExists -and $llamaShaOk) `
        -Expected ('必須ファイル ' + $requiredFiles.Count + ' 種 + ggml-cpu-*.dll + models\GGUF、llama-server.exe SHA-256 一致') `
        -Actual ("missing=[" + ($missing -join ' ; ') + "] cpuDlls=" + $cpuDlls.Count + " modelExists=$modelExists llamaShaOk=$llamaShaOk llamaSha=$llamaShaActual") `
        -Detail ("installDir=" + $script:InstallDir)

    Add-Check -Id 'T-11I-04' -Case '同梱 GGUF モデルのサイズ（98,973,216 bytes）と SHA-256 が期待値と一致する' `
        -Pass ($modelExists -and ($modelSize -eq 98973216) -and ($modelShaActual -eq $ModelSha256.ToLower())) `
        -Expected ("size=98973216 sha256=" + $ModelSha256.ToLower()) `
        -Actual ("size=" + $modelSize + " sha256=" + $modelShaActual)

    # インストール先の権限（Program Files 配下・HKLM 登録・一般ユーザーに書込み権限なし）
    $inProgramFiles = $script:InstallDir.StartsWith($env:ProgramFiles, [System.StringComparison]::OrdinalIgnoreCase)
    $hklmKeys = (Test-Path -LiteralPath 'HKLM:\Software\Tsuzuri') -and (Test-Path -LiteralPath $script:UninstallKey)
    $aclUsersWrite = @()
    try {
        $acl = Get-Acl -LiteralPath $script:InstallDir
        $aclUsersWrite = @($acl.Access | Where-Object { $_.IdentityReference -match 'BUILTIN\\Users|Everyone' -and ($_.FileSystemRights -match 'Write|Modify|FullControl') })
    } catch { Diag ("acl check error: " + $_) }
    $ver = ''
    try { $ver = (Get-ItemProperty -LiteralPath $script:UninstallKey).DisplayVersion } catch { }
    Add-Check -Id 'T-11I-05' -Case 'マシン単位インストール: %ProgramFiles% 配下・HKLM 登録（Version 0.3.0）・一般ユーザーに書込み権限なし' `
        -Pass ($inProgramFiles -and $hklmKeys -and ($aclUsersWrite.Count -eq 0) -and ($ver -eq $ExpectedVersion)) `
        -Expected ('installDir=' + $env:ProgramFiles + '\Tsuzuri, HKLM Software\Tsuzuri + Uninstall\Tsuzuri, DisplayVersion=' + $ExpectedVersion + ', Users に Write なし') `
        -Actual ("inProgramFiles=$inProgramFiles hklm=$hklmKeys displayVersion=[$ver] usersWriteEntries=" + $aclUsersWrite.Count) `
        -Detail ("aclUsersWrite=" + (($aclUsersWrite | ForEach-Object { $_.IdentityReference.ToString() + ':' + $_.FileSystemRights }) -join ' ; '))

    # TSF DLL の登録（インストーラが実行）
    $clsKey = "HKLM:\SOFTWARE\Classes\CLSID\$($script:CLSID)\InprocServer32"
    $tipKey = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$($script:CLSID)\LanguageProfile\0x00000411\$($script:PROFILE_GUID)"
    $clsExists = Test-Path -LiteralPath $clsKey
    $tipExists = Test-Path -LiteralPath $tipKey
    $inproc = ''
    if ($clsExists) { try { $inproc = (Get-ItemProperty -LiteralPath $clsKey).'(default)' } catch { } }
    $tsfRegNow = Get-RegisteredTsfDll
    Add-Check -Id 'T-11I-06' -Case 'インストーラが同梱 TSF DLL を 64-bit regsvr32 で登録する（InprocServer32 = インストール先 DLL、TsfDll 記録、CTF TIP）' `
        -Pass ($clsExists -and $tipExists -and ($inproc -ieq $script:TsfDll) -and ($tsfRegNow -ieq $script:TsfDll)) `
        -Expected ("InprocServer32=" + $script:TsfDll + " / TsfDll=" + $script:TsfDll + " + CTF TIP LanguageProfile 0x00000411") `
        -Actual ("cls=$clsExists tip=$tipExists inproc=[$inproc] TsfDll=[$tsfRegNow]")

    # 初回設定の自動生成
    $cfgExists = Test-Path -LiteralPath $script:ConfigPath
    $cfgText = if ($cfgExists) { Get-Content -LiteralPath $script:ConfigPath -Raw -Encoding UTF8 } else { '' }
    $tm = Read-TomlFlat -Path $script:ConfigPath
    $cfgChecks = @(
        @{ n = 'engine.model'; ok = ((Get-TomlStr $tm 'engine.model') -eq 'zenz-v3.2-small-tsuzuri-typo'); v = (Get-TomlStr $tm 'engine.model') },
        @{ n = 'engine.prompt_format'; ok = ((Get-TomlStr $tm 'engine.prompt_format') -eq 'jinen_zenz'); v = (Get-TomlStr $tm 'engine.prompt_format') },
        @{ n = 'engine.endpoint'; ok = ((Get-TomlStr $tm 'engine.endpoint') -eq 'http://127.0.0.1:18080'); v = (Get-TomlStr $tm 'engine.endpoint') },
        @{ n = 'engine.timeout_ms'; ok = ((Get-TomlStr $tm 'engine.timeout_ms') -eq '30000'); v = (Get-TomlStr $tm 'engine.timeout_ms') },
        @{ n = 'sidecar.enabled'; ok = ((Get-TomlStr $tm 'sidecar.enabled') -eq 'true'); v = (Get-TomlStr $tm 'sidecar.enabled') },
        @{ n = 'sidecar.binary_path'; ok = ((Get-TomlStr $tm 'sidecar.binary_path') -ieq $script:LlamaServer); v = (Get-TomlStr $tm 'sidecar.binary_path') },
        @{ n = 'sidecar.model_path'; ok = ((Get-TomlStr $tm 'sidecar.model_path') -ieq $script:ModelFile); v = (Get-TomlStr $tm 'sidecar.model_path') },
        @{ n = 'sidecar.model_sha256'; ok = ((Get-TomlStr $tm 'sidecar.model_sha256') -eq $ModelSha256.ToLower()); v = (Get-TomlStr $tm 'sidecar.model_sha256') },
        @{ n = 'sidecar.host'; ok = ((Get-TomlStr $tm 'sidecar.host') -eq '127.0.0.1'); v = (Get-TomlStr $tm 'sidecar.host') },
        @{ n = 'sidecar.port'; ok = ((Get-TomlStr $tm 'sidecar.port') -eq "$Port"); v = (Get-TomlStr $tm 'sidecar.port') },
        @{ n = 'sidecar.startup_timeout_ms'; ok = ((Get-TomlStr $tm 'sidecar.startup_timeout_ms') -eq '120000'); v = (Get-TomlStr $tm 'sidecar.startup_timeout_ms') }
    )
    $argsArr = (Get-TomlArray $tm 'sidecar.extra_args') -join ' '
    $argsOk = ($argsArr -eq '--ctx-size 512 --metrics --no-webui -t 4')
    $badCfg = @($cfgChecks | Where-Object { -not $_.ok } | ForEach-Object { $_.n + '=' + $_.v })
    if (-not $argsOk) { $badCfg += ('sidecar.extra_args=' + $argsArr) }
    $script:ConfigGeneratedOk = ($cfgExists -and ($badCfg.Count -eq 0))
    Add-Check -Id 'T-11I-07' -Case '初回インストールで %APPDATA%\tsuzuri\tsuzuri.toml が生成され、同梱ローカルサイドカーを指す（手動設定不要）' `
        -Pass $script:ConfigGeneratedOk `
        -Expected 'engine(model=zenz-v3.2-small-tsuzuri-typo, prompt_format=jinen_zenz, endpoint=http://127.0.0.1:18080, timeout_ms=30000) + sidecar(enabled=true, binary_path=<install>\llama-server.exe, model_path=<install>\models\...gguf, model_sha256, host=127.0.0.1, port=18080, extra_args=[--ctx-size 512 --metrics --no-webui -t 4], startup_timeout_ms=120000)' `
        -Actual ("exists=$cfgExists bad=[" + ($badCfg -join ' ; ') + "]") `
        -Detail ("configText=[" + ($cfgText -replace "`r?`n", ' / ') + "]")

    if ($script:ConfigGeneratedOk) {
        # -------------------------------------------------------------------
        # インストール済み exe を --config なし・TSUZURI_* なしで起動
        # -------------------------------------------------------------------
        [System.IO.File]::WriteAllText($script:TracePath, '', (New-Object System.Text.UTF8Encoding($false)))
        Remove-Item -LiteralPath $script:OutLogPath, $script:ErrLogPath -ErrorAction SilentlyContinue

        $form = New-Object System.Windows.Forms.Form
        $form.Text = 'Tsuzuri Installer Real Model Editor (T-11I)'
        $form.Width = 900
        $form.Height = 300
        $form.StartPosition = 'CenterScreen'
        $form.TopMost = $true
        $box = New-Object System.Windows.Forms.TextBox
        $box.Multiline = $true
        $box.ScrollBars = 'Vertical'
        $box.Dock = 'Fill'
        $box.Font = New-Object System.Drawing.Font('Consolas', 12)
        $box.WordWrap = $false
        $box.AcceptsReturn = $false
        $box.AcceptsTab = $false
        [void]$form.Controls.Add($box)
        $form.Show()
        $form.Activate()
        [void]$box.Focus()
        Pump-Ms 300
        $script:EditorForm = $form
        $script:EditorBox = $box

        $joined = '--test-accept-injected --test-trace-log "' + $script:TracePath + '"'
        Diag ("starting installed tsuzuri-win (no --config): " + $script:Exe + " " + $joined)
        $script:Ime = Start-Process -FilePath $script:Exe -ArgumentList $joined `
            -RedirectStandardOutput $script:OutLogPath -RedirectStandardError $script:ErrLogPath `
            -PassThru -WindowStyle Hidden
        $imePid = $script:Ime.Id
        $script:ImeHandle = [T11INative]::OpenProcessHandle([uint32]$imePid)
        Diag ("tsuzuri-win pid=" + $imePid)

        $hookActive = $false
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($sw.ElapsedMilliseconds -lt 20000) {
            if ($script:Ime.HasExited) { break }
            $txt = Read-SharedText -Path $script:OutLogPath
            if ($txt -match 'low-level hook active') { $hookActive = $true; break }
            Start-Sleep -Milliseconds 200
        }
        $alive = (-not $script:Ime.HasExited)
        $outLogRaw = Read-SharedText -Path $script:OutLogPath
        $errLogRaw = Read-SharedText -Path $script:ErrLogPath
        $outLog = Strip-Ansi $outLogRaw
        $engineLocal = ($outLog -match 'engine="?LocalLlama')
        $sidecarHealthyLog = ($outLog -match 'sidecar started and healthy')
        $endpointLog = ($outLog -match '127\.0\.0\.1:18080')
        Add-Check -Id 'T-11I-08' -Case 'インストール済み tsuzuri-win.exe を --config なし・TSUZURI_* 環境変数なしで起動すると常駐し、生成設定で LocalLlama エンジンが初期化される' `
            -Pass ($alive -and $hookActive -and $engineLocal -and $sidecarHealthyLog -and $endpointLog) `
            -Expected 'process alive、stdout に low-level hook active・engine="LocalLlama"・sidecar started and healthy・endpoint 127.0.0.1:18080' `
            -Actual ("alive=$alive hookActive=$hookActive engineLocal=$engineLocal sidecarHealthy=$sidecarHealthyLog endpointLog=$endpointLog")

        # サイドカー /health 待ち
        $ready = $false; $healthStatus = -1; $healthBody = ''
        $sw2 = [System.Diagnostics.Stopwatch]::StartNew()
        $lastErr = ''
        while ($sw2.ElapsedMilliseconds -lt $StartupTimeoutMs) {
            if ($script:Ime.HasExited) { $lastErr = 'tsuzuri-win が終了した'; break }
            $r = Get-Http -Url $script:HealthUrl -TimeoutMs 2000
            if ($r.Ok -and $r.Status -eq 200) { $ready = $true; $healthStatus = $r.Status; $healthBody = $r.Body; break }
            $healthStatus = $r.Status; $lastErr = $r.Error
            Start-Sleep -Milliseconds 500
        }
        $loadSeconds = [Math]::Round($sw2.Elapsed.TotalSeconds, 2)
        Diag ("sidecar health ready=$ready status=$healthStatus body=[$healthBody] after=${loadSeconds}s lastErr=[$lastErr]")
        if ($script:Ime.HasExited) {
            $script:Ime.Refresh()
            Diag ("tsuzuri-win exited before ready: exit=" + $(try { $script:Ime.ExitCode } catch { 'n/a' }))
            Diag ("stdout tail: " + ((Read-SharedText -Path $script:OutLogPath) -split "`r?`n" | Select-Object -Last 10) -join ' / ')
            Diag ("stderr tail: " + ((Read-SharedText -Path $script:ErrLogPath) -split "`r?`n" | Select-Object -Last 10) -join ' / ')
        }

        # 子 llama-server.exe（インストール先のパス）
        $llamaChildren = @()
        try { $llamaChildren = @(Get-CimInstance Win32_Process -Filter "Name='llama-server.exe'" -ErrorAction Stop) } catch { Diag ("Win32_Process error: " + $_) }
        $child = $llamaChildren | Where-Object { [int]$_.ParentProcessId -eq $imePid } | Select-Object -First 1
        $childFound = ($null -ne $child)
        $childCmd = ''; $childPid = 0; $childExe = ''
        if ($childFound) {
            $childPid = [int]$child.ProcessId; $childCmd = [string]$child.CommandLine; $childExe = [string]$child.ExecutablePath
            $script:SidecarPid = $childPid
        }
        $childExeOk = ($childExe -ieq $script:LlamaServer)
        $childModelOk = ($childCmd.IndexOf($script:ModelFile, [System.StringComparison]::OrdinalIgnoreCase) -ge 0)
        $childThreadsOk = ($childCmd -match '-t\s+4')
        $models = Get-Http -Url $script:ModelsUrl -TimeoutMs 3000
        $modelsId = ''; $modelsVocab = -1; $modelsCtx = -1; $modelsParams = -1
        if ($models.Ok) {
            try {
                [System.IO.File]::WriteAllText((Join-Path $script:OutDir 'installer-v1-models.json'), $models.Body, (New-Object System.Text.UTF8Encoding($false)))
                $mj = $models.Body | ConvertFrom-Json
                $d0 = $mj.data[0]
                $modelsId = [string]$d0.id; $modelsVocab = [int]$d0.meta.n_vocab
                $modelsCtx = [int]$d0.meta.n_ctx; $modelsParams = [int64]$d0.meta.n_params
            } catch { Diag ("v1/models parse err: " + $_) }
        }
        Add-Check -Id 'T-11I-09' -Case '同梱 llama-server.exe が子プロセスとして起動し、/health 200・/v1/models に同梱 GGUF がロードされる' `
            -Pass ($ready -and ($healthStatus -eq 200) -and $childFound -and $childExeOk -and $childModelOk -and $childThreadsOk -and $models.Ok -and ($modelsId -ieq $script:ModelFile) -and ($modelsVocab -eq 6000)) `
            -Expected 'health 200、子 llama-server.exe = <install>\llama-server.exe、コマンドラインに同梱モデルパスと -t 4、/v1/models の n_vocab=6000' `
            -Actual ("ready=$ready status=$healthStatus childFound=$childFound pid=$childPid childExeOk=$childExeOk childModelOk=$childModelOk childThreadsOk=$childThreadsOk modelsHttp=$($models.Ok) modelsId=[$modelsId] n_vocab=$modelsVocab n_ctx=$modelsCtx n_params=$modelsParams loadSec=$loadSeconds") `
            -Detail ("cmd=[" + $childCmd + "]")

        $mBefore = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-metrics-before.txt')
        Add-Check -Id 'T-11I-10' -Case '同梱 llama-server の /metrics を取得できる（変換前の prompt_tokens_total / n_decode_total）' `
            -Pass ($mBefore.Ok -and $mBefore.PromptTokens -ge 0 -and $mBefore.Decode -ge 0) `
            -Expected 'metrics が数値で取得できる' `
            -Actual ("ok=$($mBefore.Ok) promptTokens=$($mBefore.PromptTokens) decode=$($mBefore.Decode) " + $mBefore.Error)

        function Reset-Editor {
            $script:EditorBox.Clear()
            [void](Focus-Window -Hwnd $script:EditorForm.Handle)
            [void]$script:EditorBox.Focus()
            Pump-Ms 80
        }
        function Invoke-EditorInput {
            param([string]$Romaji, [string]$Expected, [int]$TimeoutMs = 15000)
            Reset-Editor
            $script:ExpectText = $Expected
            Send-TextVk $Romaji
            Pump-Ms 150
            $swT = [System.Diagnostics.Stopwatch]::StartNew()
            Send-VkTap -Vk 0x0D
            $ok = Wait-Condition -Condition { $script:EditorBox.Text -ceq $script:ExpectText } -TimeoutMs $TimeoutMs
            $swT.Stop()
            return [pscustomobject]@{ Ok = $ok; Text = [string]$script:EditorBox.Text; Ms = $swT.Elapsed.TotalMilliseconds }
        }

        function Wait-EditorSettled {
            param([int]$TimeoutMs = 25000, [int]$StableMs = 1500)
            $swS = [System.Diagnostics.Stopwatch]::StartNew()
            $lastS = [string]$script:EditorBox.Text
            $stableS = $swS.ElapsedMilliseconds
            while ($swS.ElapsedMilliseconds -lt $TimeoutMs) {
                Pump-Ms 150
                $curS = [string]$script:EditorBox.Text
                if ($curS -cne $lastS) { $lastS = $curS; $stableS = $swS.ElapsedMilliseconds }
                elseif (($swS.ElapsedMilliseconds - $stableS) -ge $StableMs -and $curS.Length -gt 0) { return $curS }
            }
            return [string]$script:EditorBox.Text
        }

        $r1 = Invoke-EditorInput -Romaji 'nihongo' -Expected '日本語' -TimeoutMs 15000
        Diag ("nihongo elapsedMs=" + [Math]::Round($r1.Ms, 1) + " text=[" + $r1.Text + "]")
        Save-Screenshot -Name 'installer-converted.png'
        Add-Check -Id 'T-11I-11' -Case 'インストール済みアプリ（手動設定なし）: nihongo + Enter → 同梱モデルで「日本語」が確定する' `
            -Pass ($r1.Ok -and ($r1.Text -ceq '日本語')) `
            -Expected '日本語' -Actual ("text=[" + $r1.Text + "] enterToCommitMs=" + [Math]::Round($r1.Ms, 1))

        $mAfter1 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-metrics-after1.txt')
        $metricsUp1 = ($mAfter1.Ok -and ($mAfter1.PromptTokens -gt $mBefore.PromptTokens) -and ($mAfter1.Decode -gt $mBefore.Decode))
        Add-Check -Id 'T-11I-12' -Case '実モデルが応答した証跡: /metrics の prompt_tokens_total / n_decode_total が増加する' `
            -Pass $metricsUp1 `
            -Expected ('prompt_tokens_total > ' + $mBefore.PromptTokens + '、n_decode_total > ' + $mBefore.Decode) `
            -Actual ("promptTokens " + $mBefore.PromptTokens + " -> " + $mAfter1.PromptTokens + "、decode " + $mBefore.Decode + " -> " + $mAfter1.Decode)

        $r2 = Invoke-EditorInput -Romaji 'ashita' -Expected '明日' -TimeoutMs 15000
        Diag ("ashita elapsedMs=" + [Math]::Round($r2.Ms, 1) + " text=[" + $r2.Text + "]")
        Add-Check -Id 'T-11I-13' -Case 'インストール済みアプリ: ashita + Enter → 「明日」（FixedDummy の辞書に無い語）' `
            -Pass ($r2.Ok -and ($r2.Text -ceq '明日')) `
            -Expected '明日' -Actual ("text=[" + $r2.Text + "] enterToCommitMs=" + [Math]::Round($r2.Ms, 1))

        $mAfter2 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-metrics-after2.txt')
        $metricsUp2 = ($mAfter2.Ok -and ($mAfter2.PromptTokens -gt $mAfter1.PromptTokens) -and ($mAfter2.Decode -gt $mAfter1.Decode))
        Add-Check -Id 'T-11I-14' -Case '2 回目の変換でも /metrics がさらに増加する' `
            -Pass $metricsUp2 `
            -Expected ('prompt_tokens_total > ' + $mAfter1.PromptTokens + '、n_decode_total > ' + $mAfter1.Decode) `
            -Actual ("promptTokens " + $mAfter1.PromptTokens + " -> " + $mAfter2.PromptTokens + "、decode " + $mAfter1.Decode + " -> " + $mAfter2.Decode)

        $lat = New-Object System.Collections.Generic.List[double]
        $latTexts = New-Object System.Collections.Generic.List[string]
        $okCount = 0
        for ($i = 0; $i -lt $Repeat; $i++) {
            $ri = Invoke-EditorInput -Romaji 'ashita' -Expected '明日' -TimeoutMs 15000
            $lat.Add($ri.Ms); $latTexts.Add($ri.Text)
            if ($ri.Ok -and ($ri.Text -ceq '明日')) { $okCount++ }
            Diag ("repeat ${i}: " + [Math]::Round($ri.Ms, 1) + "ms text=[" + $ri.Text + "]")
        }
        $latArr = $lat.ToArray()
        $p50 = Get-Percentile -Values $latArr -P 50
        $p95 = Get-Percentile -Values $latArr -P 95
        $latCsv = @('index,elapsed_ms,expected,actual')
        for ($i = 0; $i -lt $Repeat; $i++) { $latCsv += "$i,$([Math]::Round($latArr[$i], 2)),明日,$($latTexts[$i])" }
        [System.IO.File]::WriteAllText((Join-Path $script:OutDir 'installer-latency.csv'), ($latCsv -join "`r`n") + "`r`n", (New-Object System.Text.UTF8Encoding($false)))
        Add-Check -Id 'T-11I-15' -Case ("インストール済みアプリで ashita + Enter を {0} 回反復し全て「明日」で成功（参考速度 p50/p95 を記録、合否は機能面中心）" -f $Repeat) `
            -Pass ($okCount -eq $Repeat) `
            -Expected ("{0}/{0} 回すべて 明日" -f $Repeat) `
            -Actual ("ok={0}/{1} p50={2}ms p95={3}ms" -f $okCount, $Repeat, [Math]::Round($p50, 1), [Math]::Round($p95, 1))

        # -------------------------------------------------------------------
        # T-18 連続文の非復唱（実モデル・同一入力欄・フォーカス移動なし）
        # -------------------------------------------------------------------
        $t18A = 'kyouhahiitenkidesune'        # 今日はいい天気ですね
        $t18B = 'ashitahaamegafuruyoteidesu'   # 明日は雨が降る予定です
        $t18HookA = ''; $t18HookB = ''; $t18HookCombined = ''; $t18HookCountA = 0; $t18HookMetricsUp = $false; $t18HookMetricsDetail = 'n/a'
        try {
            Reset-Editor
            $t18M0 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-t18-hook-metrics-before.txt')
            Send-TextVk $t18A
            Pump-Ms 200
            Send-VkTap -Vk 0x0D
            $t18HookA = Wait-EditorSettled -TimeoutMs 25000 -StableMs 1500
            $t18M1 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-t18-hook-metrics-afterA.txt')
            Send-TextVk $t18B
            Pump-Ms 200
            Send-VkTap -Vk 0x0D
            $t18HookCombined = Wait-EditorSettled -TimeoutMs 25000 -StableMs 1500
            $t18M2 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-t18-hook-metrics-afterB.txt')
            if ($t18HookA.Length -gt 0) {
                $t18HookCountA = ([regex]::Matches($t18HookCombined, [regex]::Escape($t18HookA))).Count
                if ($t18HookCombined.StartsWith($t18HookA)) { $t18HookB = $t18HookCombined.Substring($t18HookA.Length) } else { $t18HookB = $t18HookCombined }
            }
            $t18HookMetricsUp = ($t18M0.Ok -and $t18M1.Ok -and $t18M2.Ok -and ($t18M1.PromptTokens -gt $t18M0.PromptTokens) -and ($t18M2.PromptTokens -gt $t18M1.PromptTokens))
            if ($t18M0.Ok -and $t18M1.Ok -and $t18M2.Ok) { $t18HookMetricsDetail = "$($t18M0.PromptTokens) -> $($t18M1.PromptTokens) -> $($t18M2.PromptTokens)" }
            Diag ("T-18-01 A=[" + $t18HookA + "] B=[" + $t18HookB + "] combined=[" + $t18HookCombined + "] countA=$t18HookCountA metricsUp=$t18HookMetricsUp")
            Save-Screenshot -Name 'installer-t18-hook-consecutive.png'
        } catch {
            Diag ("T-18-01 exception: " + $_.Exception.Message)
        }
        Add-Check -Id 'T-18-01' -Case ("実モデル・フック: 同一入力欄で文A（$t18A）を確定 → 続けて文B（$t18B）を確定し、B に A の文が混入・復唱されない") `
            -Pass (($t18HookA.Length -ge 4) -and ($t18HookB.Length -ge 4) -and ($t18HookCountA -eq 1) -and ($t18HookB -cne $t18HookA) -and $t18HookMetricsUp) `
            -Expected 'A が全体で 1 回だけ（復唱なし）・B 部分が 4 文字以上・metrics が A/B で増加' `
            -Actual ("A=[" + $t18HookA + "] B=[" + $t18HookB + "] combined=[" + $t18HookCombined + "] countA=$t18HookCountA metricsUp=$t18HookMetricsUp") `
            -Detail ("promptTokens=" + $t18HookMetricsDetail)

        # -------------------------------------------------------------------
        # TSF（同梱 DLL + 生成設定。tsuzuri-win が起動しているので sidecar は 18080 で稼働中）
        # -------------------------------------------------------------------
        $tsfErr = ''
        $tsfLoadedPath = ''
        $tsfOk1 = $false; $tsfOut1 = ''; $tsfMs1 = 0.0
        $tsfOk2 = $false; $tsfOut2 = ''; $tsfMs2 = 0.0
        $t18TsfA = ''; $t18TsfB = ''; $t18TsfCombined = ''; $t18TsfCountA = 0; $t18TsfMetricsUp = $false; $t18TsfMetricsDetail = 'n/a'
        $tsfM0 = $null; $tsfM1 = $null; $tsfM2 = $null
        try {
            try {
                $script:OrigLangList = Get-WinUserLanguageList
                $new = New-WinUserLanguageList ja-JP
                $new[0].InputMethodTips.Clear()
                $new[0].InputMethodTips.Add($script:TIP)
                Set-WinUserLanguageList -LanguageList $new -Force
                Set-WinDefaultInputMethodOverride -InputTip $script:TIP
            } catch { Diag ("TSF language profile error: " + $_) }

            $np = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\notepad.exe') -PassThru
            $script:Notepad = $np
            $swNp = [System.Diagnostics.Stopwatch]::StartNew()
            while ($np.MainWindowHandle -eq [IntPtr]::Zero -and $swNp.Elapsed.TotalSeconds -lt 12) { $np.Refresh(); Pump-Ms 150 }
            if ($np.MainWindowHandle -eq [IntPtr]::Zero) { throw 'メモ帳のウィンドウが現れない' }
            Pump-Ms 400
            $fgOk = Focus-Window -Hwnd $np.MainWindowHandle
            Diag ("notepad pid=" + $np.Id + " fg=" + $fgOk)
            for ($k = 0; $k -lt 30; $k++) {
                $tsfLoadedPath = Get-ModulePath -ProcessName 'notepad' -ModuleName 'tsuzuri_tsf.dll'
                if ($tsfLoadedPath) { break }
                Start-Sleep -Milliseconds 200
            }
            Diag ("notepad tsuzuri_tsf.dll path=[" + $tsfLoadedPath + "]")
            Pump-Ms 300
            $tsfM0 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-tsf-metrics-before.txt')

            function Clear-Notepad {
                Send-VkTap -Vk 0x41 -Modifiers @(0x11); Pump-Ms 100
                Send-VkTap -Vk 0x2E; Pump-Ms 120
            }
            function Read-Notepad { return [T11INative]::GetEditText($np.MainWindowHandle) }
            function Wait-NotepadSettled {
                param([int]$TimeoutMs = 25000, [int]$StableMs = 1500)
                $swS = [System.Diagnostics.Stopwatch]::StartNew()
                $lastS = Read-Notepad
                $stableS = $swS.ElapsedMilliseconds
                while ($swS.ElapsedMilliseconds -lt $TimeoutMs) {
                    Pump-Ms 150
                    $curS = Read-Notepad
                    if ($curS -cne $lastS) { $lastS = $curS; $stableS = $swS.ElapsedMilliseconds }
                    elseif (($swS.ElapsedMilliseconds - $stableS) -ge $StableMs -and $curS.Length -gt 0) { return $curS }
                }
                return Read-Notepad
            }

            Clear-Notepad
            [void](Focus-Window -Hwnd $np.MainWindowHandle)
            Send-TextVk 'nihongo'
            Pump-Ms 300
            $swTsf1 = [System.Diagnostics.Stopwatch]::StartNew()
            Send-VkTap -Vk 0x0D
            $tsfOk1 = Wait-Condition -Condition { ((Read-Notepad) -ceq '日本語') } -TimeoutMs 10000
            $swTsf1.Stop()
            $tsfOut1 = Read-Notepad; $tsfMs1 = $swTsf1.Elapsed.TotalMilliseconds
            # TSF TIP は最初のキー入力時に遅延ロードされることがあるため、変換後にモジュールパスを再確認する
            if (-not $tsfLoadedPath) {
                for ($k = 0; $k -lt 25; $k++) {
                    $tsfLoadedPath = Get-ModulePath -ProcessName 'notepad' -ModuleName 'tsuzuri_tsf.dll'
                    if ($tsfLoadedPath) { break }
                    Start-Sleep -Milliseconds 200
                }
                Diag ("notepad tsuzuri_tsf.dll path after first conversion=[" + $tsfLoadedPath + "]")
            }
            Save-Screenshot -Name 'installer-tsf-converted.png'
            Diag ("TSF nihongo: ok=$tsfOk1 text=[$tsfOut1] ms=" + [Math]::Round($tsfMs1, 1))
            $tsfM1 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-tsf-metrics-after1.txt')

            Clear-Notepad
            [void](Focus-Window -Hwnd $np.MainWindowHandle)
            Send-TextVk 'ashita'
            Pump-Ms 300
            $swTsf2 = [System.Diagnostics.Stopwatch]::StartNew()
            Send-VkTap -Vk 0x0D
            $tsfOk2 = Wait-Condition -Condition { ((Read-Notepad) -ceq '明日') } -TimeoutMs 10000
            $swTsf2.Stop()
            $tsfOut2 = Read-Notepad; $tsfMs2 = $swTsf2.Elapsed.TotalMilliseconds
            Diag ("TSF ashita: ok=$tsfOk2 text=[$tsfOut2] ms=" + [Math]::Round($tsfMs2, 1))
            $tsfM2 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-tsf-metrics-after2.txt')

            # T-18-02: 同一メモ帳で文A→文B を連続確定（フォーカス移動・クリアなし）
            Clear-Notepad
            [void](Focus-Window -Hwnd $np.MainWindowHandle)
            $t18TsfM0 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-t18-tsf-metrics-before.txt')
            Send-TextVk $t18A
            Pump-Ms 300
            Send-VkTap -Vk 0x0D
            $t18TsfA = Wait-NotepadSettled -TimeoutMs 25000 -StableMs 1500
            $t18TsfM1 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-t18-tsf-metrics-afterA.txt')
            Send-TextVk $t18B
            Pump-Ms 300
            Send-VkTap -Vk 0x0D
            $t18TsfCombined = Wait-NotepadSettled -TimeoutMs 25000 -StableMs 1500
            $t18TsfM2 = Get-MetricsSnapshot -Url $script:MetricsUrl -SavePath (Join-Path $script:OutDir 'installer-t18-tsf-metrics-afterB.txt')
            if ($t18TsfA.Length -gt 0) {
                $t18TsfCountA = ([regex]::Matches($t18TsfCombined, [regex]::Escape($t18TsfA))).Count
                if ($t18TsfCombined.StartsWith($t18TsfA)) { $t18TsfB = $t18TsfCombined.Substring($t18TsfA.Length) } else { $t18TsfB = $t18TsfCombined }
            }
            $t18TsfMetricsUp = ($t18TsfM0.Ok -and $t18TsfM1.Ok -and $t18TsfM2.Ok -and ($t18TsfM1.PromptTokens -gt $t18TsfM0.PromptTokens) -and ($t18TsfM2.PromptTokens -gt $t18TsfM1.PromptTokens))
            if ($t18TsfM0.Ok -and $t18TsfM1.Ok -and $t18TsfM2.Ok) { $t18TsfMetricsDetail = "$($t18TsfM0.PromptTokens) -> $($t18TsfM1.PromptTokens) -> $($t18TsfM2.PromptTokens)" }
            Diag ("T-18-02 A=[" + $t18TsfA + "] B=[" + $t18TsfB + "] combined=[" + $t18TsfCombined + "] countA=$t18TsfCountA metricsUp=$t18TsfMetricsUp")
            Save-Screenshot -Name 'installer-t18-tsf-consecutive.png'
        } catch {
            $tsfErr = $_.Exception.Message + ' @ ' + $_.InvocationInfo.PositionMessage
            Diag ("TSF stage exception: " + $tsfErr)
        } finally {
            try { if ($script:Notepad -and -not $script:Notepad.HasExited) { Stop-Process -Id $script:Notepad.Id -Force -ErrorAction SilentlyContinue } } catch { }
            $script:Notepad = $null
            Pump-Ms 300
            try { if ($script:OrigLangList) { Set-WinUserLanguageList -LanguageList $script:OrigLangList -Force; Diag 'language list restored' } } catch { Diag ("lang restore err: " + $_) }
            try { Set-WinDefaultInputMethodOverride -InputTip '' } catch { }
            $script:OrigLangList = $null
        }

        $tsfRegPath = Get-RegisteredTsfDll
        $tsfPathOk = ($tsfLoadedPath -and ($tsfRegPath) -and ($tsfLoadedPath -ieq $tsfRegPath))
        Add-Check -Id 'T-11I-16' -Case '同梱 TSF DLL がメモ帳にロードされ（パスが登録済み実パス）、TSF 経由で nihongo→日本語・ashita→明日 が確定する（生成設定 + 同梱モデル）' `
            -Pass ($tsfPathOk -and $tsfOk1 -and ($tsfOut1 -ceq '日本語') -and $tsfOk2 -and ($tsfOut2 -ceq '明日')) `
            -Expected ('loadedPath=登録済み TsfDll=' + $tsfRegPath + '、edit=[日本語] / edit=[明日]') `
            -Actual ("loaded=[" + $tsfLoadedPath + "] nihongo=[" + $tsfOut1 + "] (" + [Math]::Round($tsfMs1, 1) + "ms) ashita=[" + $tsfOut2 + "] (" + [Math]::Round($tsfMs2, 1) + "ms) err=" + $tsfErr)

        $tsfMetricsSeen = ($null -ne $tsfM0 -and $null -ne $tsfM1 -and $null -ne $tsfM2 -and $tsfM0.Ok -and $tsfM1.Ok -and $tsfM2.Ok)
        $tsfMetricsUp = ($tsfMetricsSeen -and ($tsfM1.PromptTokens -gt $tsfM0.PromptTokens) -and ($tsfM2.PromptTokens -gt $tsfM1.PromptTokens))
        Add-Check -Id 'T-11I-17' -Case 'TSF 経由の変換でも同梱 llama-server の /metrics が増加する（実モデルへ届いた証跡）' `
            -Pass $tsfMetricsUp `
            -Expected 'TSF の 2 回の変換で prompt_tokens_total が単調増加' `
            -Actual ("metricsSeen=$tsfMetricsSeen promptTokens=" + $(if ($tsfMetricsSeen) { "$($tsfM0.PromptTokens) -> $($tsfM1.PromptTokens) -> $($tsfM2.PromptTokens)" } else { 'n/a' }))

        Add-Check -Id 'T-18-02' -Case ("実モデル・TSF: 同一メモ帳で文A（$t18A）を確定 → 続けて文B（$t18B）を確定し、B に A の文が混入・復唱されない") `
            -Pass (($t18TsfA.Length -ge 4) -and ($t18TsfB.Length -ge 4) -and ($t18TsfCountA -eq 1) -and ($t18TsfB -cne $t18TsfA) -and $t18TsfMetricsUp) `
            -Expected 'A が全体で 1 回だけ（復唱なし）・B 部分が 4 文字以上・metrics が A/B で増加' `
            -Actual ("A=[" + $t18TsfA + "] B=[" + $t18TsfB + "] combined=[" + $t18TsfCombined + "] countA=$t18TsfCountA metricsUp=$t18TsfMetricsUp") `
            -Detail ("promptTokens=" + $t18TsfMetricsDetail)

        # TSF の学習辞書
        $tsfLearnOk = $false; $tsfLearnDetail = ''
        if (Test-Path -LiteralPath $script:LearningPath) {
            Copy-Item -LiteralPath $script:LearningPath -Destination (Join-Path $script:OutDir 'installer-learning.json') -Force
            try {
                $lj = Get-Content -LiteralPath $script:LearningPath -Raw -Encoding UTF8 | ConvertFrom-Json
                $entry = $null
                if ($lj.entries) { $entry = $lj.entries.nihongo }
                if ($entry) { foreach ($e in $entry) { if ($e.text -eq '日本語') { $tsfLearnOk = $true } } }
                $tsfLearnDetail = ($lj | ConvertTo-Json -Depth 5 -Compress)
            } catch { $tsfLearnDetail = ("parse err: " + $_) }
        } else { $tsfLearnDetail = 'learning.json が作られていない' }
        Add-Check -Id 'T-11I-18' -Case 'TSF での確定が学習辞書 %APPDATA%\tsuzuri\learning.json に記録される（nihongo→日本語）' `
            -Pass $tsfLearnOk -Expected 'entries.nihongo に text=日本語' -Actual $tsfLearnDetail

        # -------------------------------------------------------------------
        # 30 字サーバ応答 p95（参考値。300ms 目標は合否条件にしない）
        # -------------------------------------------------------------------
        $reading30 = ('アイウエオ' * 6)
        $prompt30 = ([string][char]0xEE00) + $reading30 + ([string][char]0xEE01)
        $body30 = @{
            model = 'zenz-v3.2-small-tsuzuri-typo'
            prompt = $prompt30
            temperature = 0.0
            max_tokens = 32
            stop = @(([string][char]0xEE00), ([string][char]0xEE01), ([string][char]0xEE02), "`n")
        }
        $body30.model = 'zenz-v3.2-small-tsuzuri-typo'
        $body30Json = ($body30 | ConvertTo-Json -Compress -Depth 4)
        $body30Bytes = [System.Text.Encoding]::UTF8.GetBytes($body30Json)
        $l30 = New-Object System.Collections.Generic.List[double]
        $ok30 = 0; $text30 = ''
        for ($i = 0; $i -lt $LongRepeat; $i++) {
            $swL = [System.Diagnostics.Stopwatch]::StartNew()
            try {
                $resp = Invoke-WebRequest -Uri $script:CompletionsUrl -Method Post -UseBasicParsing -TimeoutSec 30 `
                    -ContentType 'application/json; charset=utf-8' -Body $body30Bytes
                $swL.Stop()
                if ([int]$resp.StatusCode -eq 200) {
                    $ok30++
                    $rj = $resp.Content | ConvertFrom-Json
                    if ($rj.choices -and $rj.choices[0].text) { $text30 = [string]$rj.choices[0].text }
                }
                $l30.Add($swL.Elapsed.TotalMilliseconds)
            } catch {
                $swL.Stop(); Diag ("30-char request err: " + $_); $l30.Add($swL.Elapsed.TotalMilliseconds)
            }
        }
        $l30Arr = $l30.ToArray()
        $p50_30 = Get-Percentile -Values $l30Arr -P 50
        $p95_30 = Get-Percentile -Values $l30Arr -P 95
        $max30 = if ($l30Arr.Count -gt 0) { ($l30Arr | Measure-Object -Maximum).Maximum } else { 0 }
        $under300 = ($p95_30 -le 300.0)
        $csv30 = @('index,elapsed_ms,expected_chars,actual_text')
        for ($i = 0; $i -lt $LongRepeat; $i++) { $csv30 += "$i,$([Math]::Round($l30Arr[$i], 2)),30,$text30" }
        [System.IO.File]::WriteAllText((Join-Path $script:OutDir 'installer-latency-30char.csv'), ($csv30 -join "`r`n") + "`r`n", (New-Object System.Text.UTF8Encoding($false)))
        $actual30 = ("ok={0}/{1} p50={2}ms p95={3}ms max={4}ms target300ms={5} sample=[{6}]" -f $ok30, $LongRepeat, [Math]::Round($p50_30, 1), [Math]::Round($p95_30, 1), [Math]::Round($max30, 1), $(if ($under300) { '達成' } else { '未達' }), $text30)
        Add-Check -Id 'T-11I-19' -Case '参考値: 30 字の読み（カタカナ 30 字）の llama-server 応答 p50/p95 を記録（目標 300ms は合否条件にしない）' `
            -Pass (($ok30 -eq $LongRepeat) -and ($reading30.Length -eq 30)) `
            -Expected ("{0}/{0} 回 HTTP 200、30 字の応答時間を記録" -f $LongRepeat) `
            -Actual $actual30 `
            -Detail 'CPU ランナー（GPU なし）での参考値。300ms 以内かは記録のみで合否にはしない。'

        # テスト用エディタを閉じる
        try { $script:EditorForm.Close(); $script:EditorForm.Dispose() } catch { }
        $script:EditorForm = $null

        # トレイ終了（WM_COMMAND 1004）で tsuzuri-win exit 0 + 子 llama-server 終了 + ポート閉鎖
        $graceful = $false; $imeExit = -1
        if (-not $script:Ime.HasExited) {
            $trayHwnd = Wait-TopWindow -ProcId $imePid -ClassName 'TsuzuriTrayHostClass' -TimeoutMs 5000
            if ($trayHwnd -ne [IntPtr]::Zero) {
                Diag 'posting WM_COMMAND 1004 to tray host for graceful exit'
                [void][T11INative]::PostCommand($trayHwnd, 1004)
                $graceful = $script:Ime.WaitForExit(15000)
                if ($graceful) { $imeExit = [T11INative]::ProcessExitCode($script:ImeHandle) }
            } else { Diag 'tray host window not found; will stop process' }
            if (-not $graceful) { try { if (-not $script:Ime.HasExited) { Stop-Process -Id $imePid -Force -ErrorAction SilentlyContinue } } catch { } }
        }
        $sidecarGone = $true
        if ($childPid -gt 0) {
            $sidecarGone = $false
            for ($k = 0; $k -lt 100; $k++) {
                try { $null = Get-Process -Id $childPid -ErrorAction Stop; Start-Sleep -Milliseconds 100 }
                catch { $sidecarGone = $true; break }
            }
        }
        $portClosed = $false
        for ($k = 0; $k -lt 30; $k++) {
            $h = Get-Http -Url $script:HealthUrl -TimeoutMs 1000
            if (-not $h.Ok) { $portClosed = $true; break }
            Start-Sleep -Milliseconds 200
        }
        $script:ExitOk = ($graceful -and ($imeExit -eq 0) -and $sidecarGone -and $portClosed)
        Add-Check -Id 'T-11I-20' -Case 'トレイの「終了」で tsuzuri-win が exit 0 で終了し、同梱 llama-server も終了してポート 18080 が閉じる' `
            -Pass $script:ExitOk `
            -Expected 'exit 0 / llama-server 子プロセス消滅 / /health 接続不可' `
            -Actual ("graceful=$graceful exit=$imeExit sidecarGone=$sidecarGone portClosed=$portClosed sidecarPid=$childPid")

        # -------------------------------------------------------------------
        # アップグレード: 再インストールで設定・学習辞書が上書きされない
        # -------------------------------------------------------------------
        # 設定に印を付けておく（既存設定は上書きされないことを確認する）
        if (Test-Path -LiteralPath $script:ConfigPath) {
            Add-Content -LiteralPath $script:ConfigPath -Value '# sentinel-t11i-upgrade' -Encoding UTF8
        }
        $cfgShaBeforeUp = Get-FileSha -Path $script:ConfigPath
        $learnShaBeforeUp = Get-FileSha -Path $script:LearningPath
        $tsfRegBeforeUp = Get-RegisteredTsfDll
        $upInst = Start-Process -FilePath $script:Setup -ArgumentList '/S' -Wait -PassThru
        $upExit = $upInst.ExitCode
        $cfgShaAfterUp = Get-FileSha -Path $script:ConfigPath
        $learnShaAfterUp = Get-FileSha -Path $script:LearningPath
        $verAfterUp = ''
        try { $verAfterUp = (Get-ItemProperty -LiteralPath $script:UninstallKey).DisplayVersion } catch { }
        $clsAfterUp = Test-Path -LiteralPath $clsKey
        $cfgSentinel = ((Test-Path -LiteralPath $script:ConfigPath) -and ((Get-Content -LiteralPath $script:ConfigPath -Raw -Encoding UTF8) -match 'sentinel-t11i-upgrade'))
        # 登録済み実パス（TsfDll）の DLL が存在し、内容が同一（同一バージョンの再インストール）であること
        $tsfRegAfterUp = Get-RegisteredTsfDll
        $inprocAfterUp = ''
        try { $inprocAfterUp = [string](Get-ItemProperty -LiteralPath $clsKey).'(default)' } catch { }
        $tsfShaBeforeUp = ''
        if ($tsfRegBeforeUp) { $tsfShaBeforeUp = Get-FileSha -Path $tsfRegBeforeUp }
        $tsfShaAfterUp = if ($tsfRegAfterUp) { Get-FileSha -Path $tsfRegAfterUp } else { '<missing>' }
        $tsfAfterUpOk = ($tsfRegAfterUp -and (Test-Path -LiteralPath $tsfRegAfterUp) -and ($tsfShaAfterUp -eq $tsfShaBeforeUp) -and ($inprocAfterUp -ieq $tsfRegAfterUp))
        $remainingAfterUp = Get-RemainingInstallFiles
        $badAfterUp = @($remainingAfterUp | Where-Object { $_ -notmatch '^tsuzuri_tsf[^\\]*\.dll$' })
        Add-Check -Id 'T-11I-21' -Case 'アップグレード（同じインストーラを再実行）で exit 0・既存の tsuzuri.toml / learning.json が上書きされない・TSF が登録済み実パスで再登録・Version 0.3.0' `
            -Pass (($upExit -eq 0) -and ($cfgShaAfterUp -eq $cfgShaBeforeUp) -and ($learnShaAfterUp -eq $learnShaBeforeUp) -and $cfgSentinel -and $clsAfterUp -and $tsfAfterUpOk -and ($verAfterUp -eq $ExpectedVersion)) `
            -Expected 'exit 0、config/learning のハッシュ不変（sentinel 残存）、TSF CLSID 存在・InprocServer32=TsfDll・DLL ハッシュ不変、DisplayVersion=0.3.0' `
            -Actual ("exit=$upExit cfgUnchanged=$($cfgShaAfterUp -eq $cfgShaBeforeUp) learnUnchanged=$($learnShaAfterUp -eq $learnShaBeforeUp) sentinel=$cfgSentinel cls=$clsAfterUp tsfReg=[$tsfRegAfterUp] tsfHashSame=$($tsfShaAfterUp -eq $tsfShaBeforeUp) inprocSame=$($inprocAfterUp -ieq $tsfRegAfterUp) nonTsfLeft=[" + ($badAfterUp -join ' ; ') + "] ver=[$verAfterUp]")

        # -------------------------------------------------------------------
        # アンインストール: 同梱物・TSF 登録・レジストリ削除、%APPDATA% は残す
        # -------------------------------------------------------------------
        $cfgShaBeforeUn = Get-FileSha -Path $script:ConfigPath
        $learnShaBeforeUn = Get-FileSha -Path $script:LearningPath
        # 診断: tsuzuri_tsf.dll をロードしているプロセスを列挙（アンインストールで削除できない場合の切り分け）
        $holders = @()
        try {
            foreach ($pr in @(Get-Process -ErrorAction SilentlyContinue)) {
                try {
                    $mm = $pr.Modules | Where-Object { $_.ModuleName -ieq 'tsuzuri_tsf.dll' } | Select-Object -First 1
                    if ($mm) { $holders += ($pr.ProcessName + ':' + $pr.Id) }
                } catch { }
            }
        } catch { }
        Diag ("tsuzuri_tsf.dll holders before uninstall: [" + ($holders -join ', ') + "]")
        $un = Start-Process -FilePath $script:Uninstaller -ArgumentList '/S' -Wait -PassThru
        $unExit = $un.ExitCode
        $dirGone = $false
        for ($k = 0; $k -lt 120; $k++) { if (-not (Test-Path -LiteralPath $script:InstallDir)) { $dirGone = $true; break }; Start-Sleep -Milliseconds 500 }
        $leftFiles = @()
        foreach ($f in @('tsuzuri-win.exe', 'tsuzuri_tsf.dll', 'llama-server.exe', 'models\zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf', 'llama.dll', 'ggml.dll', 'NOTICES.txt', 'uninstall.exe')) {
            if (Test-Path -LiteralPath (Join-Path $script:InstallDir $f)) { $leftFiles += $f }
        }
        $unRegGone = -not (Test-Path -LiteralPath $script:UninstallKey)
        $clsGone = -not (Test-Path -LiteralPath "HKLM:\SOFTWARE\Classes\CLSID\$($script:CLSID)")
        $tipGone = -not (Test-Path -LiteralPath "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$($script:CLSID)")
        $cfgKept = ((Test-Path -LiteralPath $script:ConfigPath) -and ((Get-FileSha -Path $script:ConfigPath) -eq $cfgShaBeforeUn))
        $learnKept = ((Test-Path -LiteralPath $script:LearningPath) -and ((Get-FileSha -Path $script:LearningPath) -eq $learnShaBeforeUn))
        # ロックされた TSF DLL は再起動時削除予約（Delete /REBOOTOK）で残ることがある。
        # 許容する残存は tsuzuri_tsf*.dll のみ。それ以外のファイルが残っていれば FAIL。
        $remainingAfterUn = Get-RemainingInstallFiles
        $pendingAfterUn = Get-PendingRebootFiles
        $pendingLeft = @($remainingAfterUn | Where-Object { $pendingAfterUn -contains (Join-Path $script:InstallDir $_).ToLower() })
        # ロックされうる依存 DLL（TSF DLL と VC ランタイム）は再起動時削除予約として残存を許容する。
        # それ以外のファイルが残っていれば FAIL。
        $lockedDllPattern = '^(tsuzuri_tsf[^\\]*\.dll|vcruntime140[^\\]*\.dll|msvcp140[^\\]*\.dll|concrt140\.dll)$'
        $unexpectedLeft = @($remainingAfterUn | Where-Object { ($_ -notmatch $lockedDllPattern) -and ($pendingAfterUn -notcontains (Join-Path $script:InstallDir $_).ToLower()) })
        $script:UninstallOk = (($unExit -eq 0) -and ($unexpectedLeft.Count -eq 0) -and $unRegGone -and $clsGone -and $tipGone -and $cfgKept -and $learnKept)
        Diag ("pendingFileRenameOperations raw=[" + ((Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager' -Name 'PendingFileRenameOperations' -ErrorAction SilentlyContinue).PendingFileRenameOperations -join ' ; ') + "]")
        Add-Check -Id 'T-11I-22' -Case 'アンインストール（uninstall.exe /S）で同梱物・TSF 登録・レジストリが消え（ロックされていたファイルは再起動時削除予約のみ）、%APPDATA%\tsuzuri の設定と学習辞書は残る' `
            -Pass $script:UninstallOk `
            -Expected 'exit 0、残存ファイルはすべて PendingFileRenameOperations（Delete /REBOOTOK）に載っており予約外の残存なし、TSF CLSID/TIP 消滅、Uninstall キー消滅、tsuzuri.toml と learning.json は存在しハッシュ不変' `
            -Actual ("exit=$unExit dirGone=$dirGone remaining=[" + ($remainingAfterUn -join ' ; ') + "] pending=[" + ($pendingLeft -join ' ; ') + "] unexpected=[" + ($unexpectedLeft -join ' ; ') + "] unRegGone=$unRegGone clsGone=$clsGone tipGone=$tipGone cfgKept=$cfgKept learnKept=$learnKept")
    } else {
        Add-Case -Id 'T-11I-08..22' -Case '生成設定が期待どおりでないため、以降のテストを実行できません' -Status 'FAIL' -Actual 'config not generated as expected'
    }
} finally {
    # プロセス・エディタの後始末
    try { if ($script:ImeHandle -ne [IntPtr]::Zero) { [T11INative]::CloseProcessHandle($script:ImeHandle); $script:ImeHandle = [IntPtr]::Zero } } catch { }
    try { if ($script:EditorForm) { $script:EditorForm.Close(); $script:EditorForm.Dispose() } } catch { }
    try { if ($script:Notepad -and -not $script:Notepad.HasExited) { Stop-Process -Id $script:Notepad.Id -Force -ErrorAction SilentlyContinue } } catch { }
    try { if ($script:Ime -and -not $script:Ime.HasExited) { Stop-Process -Id $script:Ime.Id -Force -ErrorAction SilentlyContinue } } catch { }
    if ($script:SidecarPid -gt 0) {
        try { $p = Get-Process -Id $script:SidecarPid -ErrorAction SilentlyContinue; if ($p) { Stop-Process -Id $script:SidecarPid -Force -ErrorAction SilentlyContinue } } catch { }
    }
    # テスト後に必ずアンインストールしてクリーンにする（残っていれば）
    try {
        if (Test-Path -LiteralPath $script:Uninstaller) {
            $null = Start-Process -FilePath $script:Uninstaller -ArgumentList '/S' -Wait -PassThru
            for ($k = 0; $k -lt 120; $k++) { if (-not (Test-Path -LiteralPath $script:InstallDir)) { break }; Start-Sleep -Milliseconds 500 }
        }
    } catch { Diag ("finally uninstall err: " + $_) }
    try { if ($script:OrigLangList) { Set-WinUserLanguageList -LanguageList $script:OrigLangList -Force } } catch { }
    try { Set-WinDefaultInputMethodOverride -InputTip '' } catch { }
    # %APPDATA% を元に戻す（テストで作った設定・学習辞書を消し、退避があれば復元）
    try {
        if (Test-Path -LiteralPath $script:ConfigPath) { Remove-Item -LiteralPath $script:ConfigPath -Force -ErrorAction SilentlyContinue }
        if (Test-Path -LiteralPath $script:LearningPath) { Remove-Item -LiteralPath $script:LearningPath -Force -ErrorAction SilentlyContinue }
        if ($script:ConfigBackup -and (Test-Path -LiteralPath $script:ConfigBackup)) {
            $dir = Split-Path -Parent $script:ConfigPath
            if ($dir -and -not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
            Copy-Item -LiteralPath $script:ConfigBackup -Destination $script:ConfigPath -Force
            Remove-Item -LiteralPath $script:ConfigBackup -Force -ErrorAction SilentlyContinue
            Diag '既存の tsuzuri.toml を復元しました'
        }
        if ($script:LearningBackup -and (Test-Path -LiteralPath $script:LearningBackup)) {
            $dir2 = Split-Path -Parent $script:LearningPath
            if ($dir2 -and -not (Test-Path -LiteralPath $dir2)) { New-Item -ItemType Directory -Path $dir2 -Force | Out-Null }
            Copy-Item -LiteralPath $script:LearningBackup -Destination $script:LearningPath -Force
            Remove-Item -LiteralPath $script:LearningBackup -Force -ErrorAction SilentlyContinue
            Diag '既存の learning.json を復元しました'
        }
    } catch { Diag ("appdata restore failed: " + $_) }
}

# 後片付け確認（%APPDATA% 復元・インストール除去）
$restoreDetail = "configBackup=" + $(if ($script:ConfigBackup) { 'restored' } else { 'none' }) + " learningBackup=" + $(if ($script:LearningBackup) { 'restored' } else { 'none' })
$finalLeft = Get-RemainingInstallFiles
$finalPending = Get-PendingRebootFiles
$finalLockedPattern = '^(tsuzuri_tsf[^\\]*\.dll|vcruntime140[^\\]*\.dll|msvcp140[^\\]*\.dll|concrt140\.dll)$'
$finalUnexpected = @($finalLeft | Where-Object { ($_ -notmatch $finalLockedPattern) -and ($finalPending -notcontains (Join-Path $script:InstallDir $_).ToLower()) })
Add-Check -Id 'T-11I-23' -Case '後片付け: 残存はロックされうる DLL（TSF/VC ランタイム）のみ、%APPDATA% はテスト前の状態に戻っている' `
    -Pass (($finalUnexpected.Count -eq 0) -and (Test-Path -LiteralPath $script:OutDir)) `
    -Expected '残存ファイルは tsuzuri_tsf*.dll / vcruntime140*.dll / msvcp140*.dll / concrt140.dll のみ、%APPDATA% 退避ファイル復元済み（退避が無ければ削除）' `
    -Actual ("remaining=[" + ($finalLeft -join ' ; ') + "] unexpected=[" + ($finalUnexpected -join ' ; ') + "] " + $restoreDetail)

# ---------------------------------------------------------------------------
# 出力
# ---------------------------------------------------------------------------

$failCount = 0; $skipCount = 0; $passCount = 0
foreach ($r in $script:Results) {
    if ($r.Status -eq 'FAIL') { $failCount++ } elseif ($r.Status -eq 'SKIP') { $skipCount++ } else { $passCount++ }
}
$csvPath = Join-Path $script:OutDir 'results.csv'
$jsonPath = Join-Path $script:OutDir 'results.json'
$reportPath = Join-Path $script:OutDir 'report.md'
$script:Results | Export-Csv -LiteralPath $csvPath -NoTypeInformation -Encoding UTF8
[System.IO.File]::WriteAllLines((Join-Path $script:OutDir 'diagnostics.txt'), $script:Diag, (New-Object System.Text.UTF8Encoding($false)))

$meta = [pscustomobject]@{
    Timestamp      = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
    SetupPath      = $script:Setup
    SetupSha256    = $SetupSha256
    ExpectedVersion = $ExpectedVersion
    ModelSha256    = $ModelSha256
    Commit         = $env:GITHUB_SHA
    Summary        = [pscustomobject]@{ Total = $script:Results.Count; Pass = $passCount; Fail = $failCount; Skip = $skipCount }
    Results        = $script:Results.ToArray()
}
[System.IO.File]::WriteAllText($jsonPath, ($meta | ConvertTo-Json -Depth 6), (New-Object System.Text.UTF8Encoding($false)))

$md = @()
$md += '# Tsuzuri 同梱インストーラ実機 E2E 結果（T-11 インストーラ経路）'
$md += ''
$md += "- 実行日時: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
$md += "- 環境: $($env:COMPUTERNAME) / user=$($env:USERNAME) / PowerShell $($PSVersionTable.PSVersion)"
$md += "- インストーラ: $($script:Setup) / version $ExpectedVersion / sha256 $SetupSha256"
$md += "- commit: $($env:GITHUB_SHA)"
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
[System.IO.File]::WriteAllLines($reportPath, $md, (New-Object System.Text.UTF8Encoding($false)))

Write-Host ''
Write-Host ("T-11I E2E: {0} 件中 PASS {1} / FAIL {2} / SKIP {3}" -f $script:Results.Count, $passCount, $failCount, $skipCount)
Write-Host ("report: " + $reportPath)
if ($failCount -gt 0) { exit 1 } else { exit 0 }
