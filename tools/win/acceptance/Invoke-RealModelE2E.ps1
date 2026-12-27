#Requires -Version 5.1
<#
.SYNOPSIS
  Tsuzuri の実モデル E2E テスト（T-11）。Windows 実機で llama-server.exe + 最終 GGUF を使う。

.DESCRIPTION
  1. 前提（llama-server.exe / GGUF の存在、GGUF の SHA-256）を確認する
  2. tsuzuri-win.exe をサイドカー有効
     ([sidecar] enabled, [engine] model + prompt_format = "jinen_zenz") で起動する
  3. サイドカーが実際に llama-server.exe を起動し /health 200・/v1/models で実 GGUF を提供して
     いること、エンジンが LocalLlama で初期化されたことを確認する
  4. テスト用エディタに nihongo + Enter を送り「日本語」が確定すること、
     ashita + Enter を送り「明日」（FixedDummy の辞書に無い語）が確定することを実測する
  5. llama-server の /metrics (prompt_tokens_total / n_decode_total) の増加と推論ログで、
     FixedDummy ではなく実モデルが応答したことを確認する
  6. 反復変換の参考速度（p50 / p95）を記録する（合否は機能面中心）
  7. トレイの終了コマンドで tsuzuri-win が exit 0 で終了し、子 llama-server も終了すること
  8. -TsfDllPath が指定されていれば、TSF TIP 経由でも実モデル変換（nihongo→日本語、ashita→明日）を
     確認する（テストが llama-server を単独起動し、TSF はローカル OpenAI 互換エンドポイントとして接続）

  PowerShell 5.1（powershell.exe -STA -File）想定。API キーは使わない。外部通信はしない。
  結果: OutDir\results.json / results.csv / report.md / diagnostics.txt / *.png / *.log
#>
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [Parameter(Mandatory = $true)][string]$SidecarBinary,
    [Parameter(Mandatory = $true)][string]$ModelPath,
    [string]$ModelSha256 = '6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04',
    [string]$OutDir = '',
    [ValidateRange(1, 20)][int]$Repeat = 5,
    [int]$StartupTimeoutMs = 120000,
    [string]$TsfDllPath = '',
    [string]$LlamaTag = '',
    [string]$LlamaZipSha256 = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }

if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot 'results-real-model' }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$script:OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$script:Exe = (Resolve-Path -LiteralPath $ExePath).Path
$script:Sidecar = (Resolve-Path -LiteralPath $SidecarBinary).Path
$script:Model = (Resolve-Path -LiteralPath $ModelPath).Path
$script:ConfigPath = Join-Path $script:OutDir 't11-config.toml'
$script:TracePath = Join-Path $script:OutDir 'tsuzuri-trace.jsonl'
$script:OutLogPath = Join-Path $script:OutDir 'tsuzuri-stdout.log'
$script:ErrLogPath = Join-Path $script:OutDir 'tsuzuri-stderr.log'
$script:ExpectedModelBytes = 98973216

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$cs = @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public class T11Native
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
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);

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
if (-not ('T11Native' -as [type])) { Add-Type -TypeDefinition $cs -Language CSharp }
$script:InputSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][T11Native+INPUT])

# ---------------------------------------------------------------------------
# 共通ヘルパー
# ---------------------------------------------------------------------------

$script:Diag = New-Object System.Collections.Generic.List[string]
$script:Results = New-Object System.Collections.Generic.List[object]
$script:AbortReason = ''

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
    $arr = New-Object 'T11Native+INPUT[]' 1
    $arr[0] = [T11Native]::Vk([uint16]$Vk, [bool]$Up)
    return [int][T11Native]::SendInput(1, $arr, $script:InputSize)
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
        $scan = [int][T11Native]::VkKeyScan($ch)
        if ($scan -lt 0) { Diag ("VkKeyScan failed: " + $ch); continue }
        $vk = $scan -band 0xFF
        if ((($scan -shr 8) -band 1) -eq 1) { Send-VkTap -Vk $vk -Modifiers @(0x10) } else { Send-VkTap -Vk $vk }
    }
}

function Focus-Window {
    param([IntPtr]$Hwnd)
    for ($attempt = 1; $attempt -le 4; $attempt++) {
        [void][T11Native]::ShowWindow($Hwnd, 5)
        [void][T11Native]::SetForegroundWindow($Hwnd)
        Pump-Ms 100
        if ([T11Native]::GetForegroundWindow() -eq $Hwnd) { return $true }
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

function Get-FreeTcpPort {
    $listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 0)
    $listener.Start()
    try { return ([System.Net.IPEndPoint]$listener.LocalEndpoint).Port } finally { $listener.Stop() }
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
        return [pscustomobject]@{ Ok = $false; PromptTokens = -1.0; Decode = -1.0; Processing = -1.0; Error = $r.Error }
    }
    if ($SavePath) { [System.IO.File]::WriteAllText($SavePath, $r.Body, (New-Object System.Text.UTF8Encoding($false))) }
    return [pscustomobject]@{
        Ok = $true
        PromptTokens = (Get-MetricValue -Text $r.Body -Name 'llamacpp:prompt_tokens_total')
        Decode = (Get-MetricValue -Text $r.Body -Name 'llamacpp:n_decode_total')
        Processing = (Get-MetricValue -Text $r.Body -Name 'llamacpp:requests_processing')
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

function Get-ModuleLoaded {
    param([string]$ProcessName, [string]$ModuleName)
    try {
        $procs = Get-Process -Name $ProcessName -ErrorAction Stop
        foreach ($p in $procs) {
            try {
                $m = $p.Modules | Where-Object { $_.ModuleName -ieq $ModuleName } | Select-Object -First 1
                if ($m) { return $true }
            } catch { }
        }
    } catch { }
    return $false
}

function Wait-TopWindow {
    param([int]$ProcId, [string]$ClassName = '', [string]$TitleContains = '', [int]$TimeoutMs = 8000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [T11Native]::FindTopWindow([uint32]$ProcId, $ClassName, $TitleContains)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 100
    }
    return [IntPtr]::Zero
}

function ConvertTo-TomlString {
    param([string]$Value)
    return '"' + $Value.Replace('\', '\\').Replace('"', '\"') + '"'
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

# ---------------------------------------------------------------------------
# 環境・前提
# ---------------------------------------------------------------------------

Diag ("time=" + (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'))
$idn = [Security.Principal.WindowsIdentity]::GetCurrent()
$prin = New-Object Security.Principal.WindowsPrincipal($idn)
Diag ("user=" + $idn.Name + " admin=" + $prin.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) +
    " ps=" + $PSVersionTable.PSVersion + " session=" + (Get-Process -Id $PID).SessionId +
    " interactive=" + [Environment]::UserInteractive)
try { Diag ("screen=" + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width + "x" + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height) } catch { }
Diag ("exe=" + $script:Exe + " commit=" + $env:GITHUB_SHA)
Diag ("sidecar=" + $script:Sidecar + " sha256=" + (Get-FileHash -LiteralPath $script:Sidecar -Algorithm SHA256).Hash.ToLower())
Diag ("model=" + $script:Model + " size=" + (Get-Item -LiteralPath $script:Model).Length)
Diag ("llama_cpp_tag=" + $LlamaTag + " zip_sha256=" + $LlamaZipSha256)

$existingWin = @(Get-Process -Name 'tsuzuri-win' -ErrorAction SilentlyContinue)
$existingLlama = @(Get-Process -Name 'llama-server' -ErrorAction SilentlyContinue)
if ($existingWin.Count -gt 0 -or $existingLlama.Count -gt 0) {
    Diag ("既存の tsuzuri-win / llama-server が稼働中です (tsuzuri=" + $existingWin.Count + " llama=" + $existingLlama.Count +
        ")。テストを中止します（終了してから再実行してください）")
    Write-Host 'T-11 ABORT: existing tsuzuri-win or llama-server process is running (exit 2)'
    exit 2
}

$modelShaActual = (Get-FileHash -LiteralPath $script:Model -Algorithm SHA256).Hash.ToLower()
$modelSize = (Get-Item -LiteralPath $script:Model).Length
$sidecarOk = Test-Path -LiteralPath $script:Sidecar
$modelShaOk = ($modelShaActual -eq $ModelSha256.ToLower())
$modelSizeOk = ($modelSize -eq $script:ExpectedModelBytes)
$prereqOk = ($sidecarOk -and $modelShaOk -and $modelSizeOk)
Add-Check -Id 'T-11-01' -Case '前提: llama-server.exe と最終 GGUF が存在し、GGUF のサイズ・SHA-256 が期待値と一致する' `
    -Pass $prereqOk `
    -Expected ("sha256=" + $ModelSha256.ToLower() + " size=" + $script:ExpectedModelBytes) `
    -Actual ("sidecar=$sidecarOk modelSha=$modelShaActual modelSize=$modelSize")

# テスト用に TSUZURI_* 環境変数をすべて消す
$envNames = @('TSUZURI_API_KEY', 'TSUZURI_CONFIG', 'TSUZURI_ENDPOINT', 'TSUZURI_ENTER_BEHAVIOR',
    'TSUZURI_LEARNING_ENABLED', 'TSUZURI_LEARNING_PATH', 'TSUZURI_MAX_TOKENS', 'TSUZURI_MODEL',
    'TSUZURI_PROMPT_FORMAT', 'TSUZURI_SIDECAR_BIN', 'TSUZURI_SIDECAR_ENABLED', 'TSUZURI_SIDECAR_HOST',
    'TSUZURI_SIDECAR_MODEL_PATH', 'TSUZURI_SIDECAR_MODEL_SHA256', 'TSUZURI_SIDECAR_MODEL_URL',
    'TSUZURI_SIDECAR_PORT', 'TSUZURI_TEMPERATURE', 'TSUZURI_TIMEOUT_MS',
    'TSUZURI_TEST_ACCEPT_INJECTED', 'TSUZURI_TEST_TRACE', 'TSUZURI_TEST_TRACE_LOG')
foreach ($n in $envNames) { Remove-Item -Path ("Env:" + $n) -ErrorAction SilentlyContinue }

$script:Ime = $null
$script:ImeHandle = [IntPtr]::Zero
$script:SidecarPid = 0
$script:TsfLlama = $null
$script:Notepad = $null
$script:EditorForm = $null
$script:EditorBox = $null
$script:OrigLangList = $null
$script:TsfRegistered = $false
$script:DefaultConfigBackup = $null
$script:LearningBackup = $null
$script:DefaultConfigPath = Join-Path $env:APPDATA 'tsuzuri\tsuzuri.toml'
$script:LearningPath = Join-Path $env:APPDATA 'tsuzuri\learning.json'
$script:HookTestDone = $false
$script:ExpectText = ''

try {

if ($prereqOk) {
[System.IO.File]::WriteAllText($script:TracePath, '', (New-Object System.Text.UTF8Encoding($false)))
Remove-Item -LiteralPath $script:OutLogPath, $script:ErrLogPath -ErrorAction SilentlyContinue

# ---------------------------------------------------------------------------
# パート 1: tsuzuri-win（低レベルフック）＋ サイドカー実モデル
# ---------------------------------------------------------------------------

$port = Get-FreeTcpPort
$cfg = @()
$cfg += '[engine]'
$cfg += 'model = "zenz-v3.2-small-tsuzuri-typo"'
$cfg += 'prompt_format = "jinen_zenz"'
$cfg += 'timeout_ms = 30000'
$cfg += 'max_tokens = 32'
$cfg += 'temperature = 0.0'
$cfg += ''
$cfg += '[sidecar]'
$cfg += 'enabled = true'
$cfg += ('binary_path = ' + (ConvertTo-TomlString $script:Sidecar))
$cfg += ('model_path = ' + (ConvertTo-TomlString $script:Model))
$cfg += ('model_sha256 = "' + $ModelSha256.ToLower() + '"')
$cfg += 'host = "127.0.0.1"'
$cfg += ('port = ' + $port)
$cfg += 'extra_args = ["--ctx-size", "512", "--metrics", "--no-webui"]'
$cfg += 'startup_timeout_ms = 120000'
$cfg += 'health_interval_ms = 2000'
$cfg += ''
$cfg += '[input]'
$cfg += 'enter_behavior = "convert_and_commit"'
$cfg += 'max_candidates = 5'
$cfg += ''
$cfg += '[learning]'
$cfg += 'enabled = false'
$cfg += ''
[System.IO.File]::WriteAllText($script:ConfigPath, ($cfg -join "`r`n") + "`r`n", (New-Object System.Text.UTF8Encoding($false)))
Diag ("port=" + $port + " config=" + $script:ConfigPath)

# テスト用エディタ（WinForms）
$form = New-Object System.Windows.Forms.Form
$form.Text = 'Tsuzuri Real Model Editor (T-11)'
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

$joined = '--config "' + $script:ConfigPath + '" --test-accept-injected --test-trace-log "' + $script:TracePath + '"'
Diag ("starting tsuzuri-win: " + $script:Exe + " " + $joined)
$script:Ime = Start-Process -FilePath $script:Exe -ArgumentList $joined `
    -RedirectStandardOutput $script:OutLogPath -RedirectStandardError $script:ErrLogPath `
    -PassThru -WindowStyle Hidden
$imePid = $script:Ime.Id
$script:ImeHandle = [T11Native]::OpenProcessHandle([uint32]$imePid)
Diag ("tsuzuri-win pid=" + $imePid + " handle=" + $script:ImeHandle.ToInt64())

# --- T-11-02 起動・常駐・フック起動 ---
$hookActive = $false
$sw = [System.Diagnostics.Stopwatch]::StartNew()
while ($sw.ElapsedMilliseconds -lt 20000) {
    if ($script:Ime.HasExited) { break }
    $txt = Read-SharedText -Path $script:OutLogPath
    if ($txt -match 'low-level hook active') { $hookActive = $true; break }
    Start-Sleep -Milliseconds 200
}
$alive = (-not $script:Ime.HasExited)
Diag ("after start: alive=$alive hookActive=$hookActive exited=$($script:Ime.HasExited)")
Add-Check -Id 'T-11-02' -Case 'tsuzuri-win がサイドカー設定で起動し常駐する（プロセス生存・フック起動ログ）' `
    -Pass ($alive -and $hookActive) `
    -Expected 'process alive, stdout に low-level hook active' `
    -Actual ("alive=$alive hookActive=$hookActive")

# --- サイドカー /health 待ち ---
$healthUrl = "http://127.0.0.1:$port/health"
$ready = $false; $healthStatus = -1; $healthBody = ''
$sw2 = [System.Diagnostics.Stopwatch]::StartNew()
$lastErr = ''
while ($sw2.ElapsedMilliseconds -lt $StartupTimeoutMs) {
    if ($script:Ime.HasExited) { $lastErr = 'tsuzuri-win が終了した'; break }
    $r = Get-Http -Url $healthUrl -TimeoutMs 2000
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

$outLogRaw = Read-SharedText -Path $script:OutLogPath
$errLogRaw = Read-SharedText -Path $script:ErrLogPath
$outLog = Strip-Ansi $outLogRaw
$errLog = Strip-Ansi $errLogRaw
$engineLocal = ($outLog -match 'engine="?LocalLlama')
$sidecarHealthyLog = ($outLog -match 'sidecar started and healthy') -or ($outLog -match 'sidecar_status=Some\("healthy')
$sidecarInitLog = ($outLog -match 'ローカル OpenAI 互換エンドポイント')
Add-Check -Id 'T-11-03' -Case 'エンジンが LocalLlama で初期化され、サイドカーが healthy になる（stdout ログ + /health 200）' `
    -Pass ($ready -and ($healthStatus -eq 200) -and $engineLocal -and $sidecarHealthyLog) `
    -Expected '/health 200 {"status":"ok"}、ログに engine=LocalLlama・sidecar started and healthy' `
    -Actual ("ready=$ready status=$healthStatus engineLocal=$engineLocal sidecarHealthyLog=$sidecarHealthyLog sidecarInitLog=$sidecarInitLog loadSec=$loadSeconds") `
    -Detail ("health=[" + $healthBody + "]")

# --- T-11-04 実 llama-server 子プロセス + /v1/models ---
$llamaChildren = @()
try { $llamaChildren = @(Get-CimInstance Win32_Process -Filter "Name='llama-server.exe'" -ErrorAction Stop) } catch { Diag ("Win32_Process error: " + $_) }
$child = $llamaChildren | Where-Object { [int]$_.ParentProcessId -eq $imePid } | Select-Object -First 1
$childFound = ($null -ne $child)
$childCmd = ''; $childPid = 0
if ($childFound) { $childPid = [int]$child.ProcessId; $childCmd = [string]$child.CommandLine; $script:SidecarPid = $childPid }
$modelsUrl = "http://127.0.0.1:$port/v1/models"
$models = Get-Http -Url $modelsUrl -TimeoutMs 3000
$modelsOk = $false; $modelsInfo = ''
$modelsId = ''; $modelsVocab = -1; $modelsCtx = -1; $modelsCtxTrain = -1; $modelsParams = -1
if ($models.Ok) {
    try {
        [System.IO.File]::WriteAllText((Join-Path $script:OutDir 't11-v1-models.json'), $models.Body, (New-Object System.Text.UTF8Encoding($false)))
        $mj = $models.Body | ConvertFrom-Json
        $d0 = $mj.data[0]
        $modelsId = [string]$d0.id
        $modelsVocab = [int]$d0.meta.n_vocab
        $modelsCtx = [int]$d0.meta.n_ctx
        $modelsCtxTrain = [int]$d0.meta.n_ctx_train
        $modelsParams = [int64]$d0.meta.n_params
        $modelsOk = $true
    } catch { $modelsInfo = $_.Exception.Message }
}
$childMentionsModel = ($childCmd.IndexOf((Split-Path -Leaf $script:Model), [System.StringComparison]::OrdinalIgnoreCase) -ge 0)
$childMentionsMetrics = ($childCmd -match '--metrics')
$childMentionsPort = ($childCmd -match ('--port\s+' + $port))
Add-Check -Id 'T-11-04' -Case '実 llama-server.exe が子プロセスとして動き、/v1/models で実 GGUF（vocab 6000）をロードしている' `
    -Pass ($childFound -and $childMentionsModel -and $childMentionsMetrics -and $childMentionsPort -and $models.Ok -and $modelsOk -and ($modelsVocab -eq 6000)) `
    -Expected 'tsuzuri-win の子に llama-server.exe（--port と --metrics、モデルパス）、/v1/models の n_vocab=6000' `
    -Actual ("childFound=$childFound pid=$childPid cmdModel=$childMentionsModel cmdMetrics=$childMentionsMetrics cmdPort=$childMentionsPort modelsHttp=$($models.Ok) modelsId=[$modelsId] n_vocab=$modelsVocab n_ctx=$modelsCtx n_ctx_train=$modelsCtxTrain n_params=$modelsParams " + $modelsInfo) `
    -Detail ("cmd=[" + $childCmd + "]")

# --- T-11-05 metrics before ---
$metricsUrl = "http://127.0.0.1:$port/metrics"
$mBefore = Get-MetricsSnapshot -Url $metricsUrl -SavePath (Join-Path $script:OutDir 't11-metrics-before.txt')
Add-Check -Id 'T-11-05' -Case 'llama-server の /metrics を取得できる（変換前の prompt_tokens_total / n_decode_total）' `
    -Pass ($mBefore.Ok -and $mBefore.PromptTokens -ge 0 -and $mBefore.Decode -ge 0) `
    -Expected 'prompt_tokens_total と n_decode_total が数値で取得できる' `
    -Actual ("ok=$($mBefore.Ok) promptTokens=$($mBefore.PromptTokens) decode=$($mBefore.Decode) " + $mBefore.Error)
Diag ("metrics before: prompt=" + $mBefore.PromptTokens + " decode=" + $mBefore.Decode)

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

# --- T-11-06 nihongo + Enter → 日本語 ---
$r6 = Invoke-EditorInput -Romaji 'nihongo' -Expected '日本語' -TimeoutMs 15000
Diag ("T-11-06 elapsedMs=" + [Math]::Round($r6.Ms, 1) + " text=[" + $r6.Text + "]")
Save-Screenshot -Name 't11-converted.png'
Add-Check -Id 'T-11-06' -Case 'テスト用エディタ: nihongo + Enter → 実モデルで「日本語」が確定する' `
    -Pass ($r6.Ok -and ($r6.Text -ceq '日本語')) `
    -Expected '日本語' `
    -Actual ("text=[" + $r6.Text + "] enterToCommitMs=" + [Math]::Round($r6.Ms, 1))

# --- T-11-07 実モデル推論の証跡 ---
$mAfter1 = Get-MetricsSnapshot -Url $metricsUrl -SavePath (Join-Path $script:OutDir 't11-metrics-after1.txt')
$metricsUp1 = ($mAfter1.Ok -and ($mAfter1.PromptTokens -gt $mBefore.PromptTokens) -and ($mAfter1.Decode -gt $mBefore.Decode))
Add-Check -Id 'T-11-07' -Case '実モデルが応答した証跡: llama-server の prompt_tokens_total / n_decode_total が増加する（/metrics）' `
    -Pass $metricsUp1 `
    -Expected ('prompt_tokens_total > ' + $mBefore.PromptTokens + '、n_decode_total > ' + $mBefore.Decode) `
    -Actual ("promptTokens " + $mBefore.PromptTokens + " -> " + $mAfter1.PromptTokens + "、decode " + $mBefore.Decode + " -> " + $mAfter1.Decode) `
    -Detail 'サイドカーの llama-server は Stdio::null で起動されるため llama-server 自身のログは収集されない。実モデルの応答は /metrics の増加・/v1/models・子プロセス・engine=LocalLlama で確認する。'
Diag ("metrics after1: prompt=" + $mAfter1.PromptTokens + " decode=" + $mAfter1.Decode)

# --- T-11-08 ashita + Enter → 明日（FixedDummy の辞書に無い語） ---
$r8 = Invoke-EditorInput -Romaji 'ashita' -Expected '明日' -TimeoutMs 15000
Diag ("T-11-08 elapsedMs=" + [Math]::Round($r8.Ms, 1) + " text=[" + $r8.Text + "]")
Add-Check -Id 'T-11-08' -Case 'テスト用エディタ: ashita + Enter → 「明日」（FixedDummy の辞書に無い語なので実モデル変換の行動証拠）' `
    -Pass ($r8.Ok -and ($r8.Text -ceq '明日')) `
    -Expected '明日（FixedDummy では あした のみ）' `
    -Actual ("text=[" + $r8.Text + "] enterToCommitMs=" + [Math]::Round($r8.Ms, 1))

# --- T-11-09 さらなる metrics 増加 ---
$mAfter2 = Get-MetricsSnapshot -Url $metricsUrl -SavePath (Join-Path $script:OutDir 't11-metrics-after2.txt')
$metricsUp2 = ($mAfter2.Ok -and ($mAfter2.PromptTokens -gt $mAfter1.PromptTokens) -and ($mAfter2.Decode -gt $mAfter1.Decode))
Add-Check -Id 'T-11-09' -Case '2 回目の変換でも metrics がさらに増加する（リクエストごとに実モデルが処理）' `
    -Pass $metricsUp2 `
    -Expected ('prompt_tokens_total > ' + $mAfter1.PromptTokens + '、n_decode_total > ' + $mAfter1.Decode) `
    -Actual ("promptTokens " + $mAfter1.PromptTokens + " -> " + $mAfter2.PromptTokens + "、decode " + $mAfter1.Decode + " -> " + $mAfter2.Decode)

# --- T-11-10 反復変換と参考速度（p50 / p95） ---
$lat = New-Object System.Collections.Generic.List[double]
$latTexts = New-Object System.Collections.Generic.List[string]
$okCount = 0
$latDetails = @()
for ($i = 0; $i -lt $Repeat; $i++) {
    $ri = Invoke-EditorInput -Romaji 'ashita' -Expected '明日' -TimeoutMs 15000
    $lat.Add($ri.Ms)
    $latTexts.Add($ri.Text)
    if ($ri.Ok -and ($ri.Text -ceq '明日')) { $okCount++ }
    $latDetails += ("[${i}:" + [Math]::Round($ri.Ms, 1) + "ms," + $(if ($ri.Ok) { 'OK' } else { 'NG' }) + "]")
    Diag ("repeat ${i}: $([Math]::Round($ri.Ms,1))ms text=[" + $ri.Text + "]")
}
$latArr = $lat.ToArray()
$p50 = Get-Percentile -Values $latArr -P 50
$p95 = Get-Percentile -Values $latArr -P 95
$minL = if ($latArr.Count -gt 0) { ($latArr | Measure-Object -Minimum).Minimum } else { 0 }
$maxL = if ($latArr.Count -gt 0) { ($latArr | Measure-Object -Maximum).Maximum } else { 0 }
$latCsv = @('index,elapsed_ms,expected,actual')
for ($i = 0; $i -lt $Repeat; $i++) {
    $latCsv += "$i,$([Math]::Round($latArr[$i], 2)),明日,$($latTexts[$i])"
}
[System.IO.File]::WriteAllText((Join-Path $script:OutDir 't11-latency.csv'), ($latCsv -join "`r`n") + "`r`n", (New-Object System.Text.UTF8Encoding($false)))
Add-Check -Id 'T-11-10' -Case ("反復変換（ashita + Enter を {0} 回）が全て「明日」で成功し、参考速度を記録する（合否は機能面中心、CPU ランナーのため速度は合否対象外）" -f $Repeat) `
    -Pass ($okCount -eq $Repeat) `
    -Expected ("{0}/{0} 回すべて 明日" -f $Repeat) `
    -Actual ("ok={0}/{1} p50={2}ms p95={3}ms min={4}ms max={5}ms" -f $okCount, $Repeat, [Math]::Round($p50, 1), [Math]::Round($p95, 1), [Math]::Round($minL, 1), [Math]::Round($maxL, 1)) `
    -Detail ("latencies=" + $latDetails)

# テスト用エディタを閉じる（TSF フェーズの邪魔をしない）
try { $script:EditorForm.Close(); $script:EditorForm.Dispose() } catch { }
$script:EditorForm = $null

# --- T-11-15 トレイ終了で tsuzuri-win とサイドカーが終了 ---
$graceful = $false; $imeExit = -1
if (-not $script:Ime.HasExited) {
    $trayHwnd = Wait-TopWindow -ProcId $imePid -ClassName 'TsuzuriTrayHostClass' -TimeoutMs 5000
    if ($trayHwnd -ne [IntPtr]::Zero) {
        Diag "posting WM_COMMAND 1004 to tray host for graceful exit"
        [void][T11Native]::PostCommand($trayHwnd, 1004)
        $graceful = $script:Ime.WaitForExit(15000)
        if ($graceful) { $imeExit = [T11Native]::ProcessExitCode($script:ImeHandle) }
    } else { Diag 'tray host window not found; will stop process' }
    if (-not $graceful) {
        try { if (-not $script:Ime.HasExited) { Stop-Process -Id $imePid -Force -ErrorAction SilentlyContinue } } catch { }
    }
}
$sidecarGone = $true
if ($childPid -gt 0) {
    $sidecarGone = $false
    for ($k = 0; $k -lt 100; $k++) {
        try { $null = Get-Process -Id $childPid -ErrorAction Stop; Start-Sleep -Milliseconds 100 }
        catch { $sidecarGone = $true; break }
    }
    if (-not $sidecarGone) { Diag ("llama-server child still alive: pid=" + $childPid) }
}
$portClosed = $false
for ($k = 0; $k -lt 30; $k++) {
    $h = Get-Http -Url $healthUrl -TimeoutMs 1000
    if (-not $h.Ok) { $portClosed = $true; break }
    Start-Sleep -Milliseconds 200
}
Add-Check -Id 'T-11-15' -Case 'トレイの「終了」で tsuzuri-win が exit 0 で終了し、子 llama-server も終了してポートが閉じる' `
    -Pass ($graceful -and ($imeExit -eq 0) -and $sidecarGone -and $portClosed) `
    -Expected 'exit 0 / llama-server 子プロセス消滅 / /health 接続不可' `
    -Actual ("graceful=$graceful exit=$imeExit sidecarGone=$sidecarGone portClosed=$portClosed sidecarPid=$childPid")
$script:HookTestDone = $true

# ---------------------------------------------------------------------------
# パート 2: TSF TIP 経由の実モデル変換（任意・- TSF DLL がある場合）
# ---------------------------------------------------------------------------
$tsfReady = (-not [string]::IsNullOrEmpty($TsfDllPath)) -and (Test-Path -LiteralPath $TsfDllPath)
if (-not $tsfReady) {
    $why = 'TsfDllPath 未指定または DLL が見つからない'
    foreach ($id in @('T-11-11', 'T-11-12', 'T-11-13', 'T-11-14')) {
        Add-Case -Id $id -Case 'TSF TIP 経由の実モデル変換' -Status 'SKIP' -Detail $why
    }
} else {
    $tsfDll = (Resolve-Path -LiteralPath $TsfDllPath).Path
    $tsfDllName = Split-Path -Leaf $tsfDll
    $CLSID = '{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}'
    $PROFILE_GUID = '{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}'
    $TIP = "0411:$CLSID$PROFILE_GUID"
    $tsfErr = ''
    $tsfRegOk = $false; $tsfTipOk = $false; $tsfNotepadLoaded = $false
    $tsfOut1 = ''; $tsfOk1 = $false; $tsfMs1 = 0.0
    $tsfOut2 = ''; $tsfOk2 = $false; $tsfMs2 = 0.0
    $tsfM0 = $null; $tsfM1 = $null; $tsfM2 = $null
    $tsfLlamaStarted = $false; $port2 = 0
    try {
        # 既存の%APPDATA%設定・学習辞書を退避して消す（TSF には環境変数でローカルエンドポイントを渡す）
        if (Test-Path -LiteralPath $script:DefaultConfigPath) {
            $script:DefaultConfigBackup = Join-Path $env:TEMP ('tsuzuri-config-backup-t11-' + [guid]::NewGuid().ToString('N') + '.toml')
            Copy-Item -LiteralPath $script:DefaultConfigPath -Destination $script:DefaultConfigBackup -Force
            Remove-Item -LiteralPath $script:DefaultConfigPath -Force
        }
        if (Test-Path -LiteralPath $script:LearningPath) {
            $script:LearningBackup = Join-Path $env:TEMP ('tsuzuri-learning-backup-t11-' + [guid]::NewGuid().ToString('N') + '.json')
            Copy-Item -LiteralPath $script:LearningPath -Destination $script:LearningBackup -Force
            Remove-Item -LiteralPath $script:LearningPath -Force
        }

        # TSF 用に llama-server を単独起動（フックは停止済み）
        $port2 = Get-FreeTcpPort
        $tsfLlamaOut = Join-Path $script:OutDir 'tsf-llama.stdout.log'
        $tsfLlamaErr = Join-Path $script:OutDir 'tsf-llama.stderr.log'
        $llamaArgs = '-m "' + $script:Model + '" --host 127.0.0.1 --port ' + $port2 + ' --ctx-size 512 --metrics --no-webui'
        Diag ("starting standalone llama-server for TSF: port=" + $port2)
        $script:TsfLlama = Start-Process -FilePath $script:Sidecar -ArgumentList $llamaArgs `
            -RedirectStandardOutput $tsfLlamaOut -RedirectStandardError $tsfLlamaErr -PassThru -WindowStyle Hidden
        $health2 = "http://127.0.0.1:$port2/health"
        $swT2 = [System.Diagnostics.Stopwatch]::StartNew()
        while ($swT2.ElapsedMilliseconds -lt $StartupTimeoutMs) {
            $r = Get-Http -Url $health2 -TimeoutMs 2000
            if ($r.Ok -and $r.Status -eq 200) { $tsfLlamaStarted = $true; break }
            if ($script:TsfLlama.HasExited) { break }
            Start-Sleep -Milliseconds 500
        }
        Diag ("TSF llama-server ready=" + $tsfLlamaStarted + " in " + [Math]::Round($swT2.Elapsed.TotalSeconds, 2) + "s")
        $tsfM0 = Get-MetricsSnapshot -Url "http://127.0.0.1:$port2/metrics" -SavePath (Join-Path $script:OutDir 't11-tsf-metrics-before.txt')

        # TSF 登録 + 言語プロファイル
        $reg = Join-Path $env:WINDIR 'System32\regsvr32.exe'
        $rp = Start-Process -FilePath $reg -ArgumentList @('/s', ('"' + $tsfDll + '"')) -Wait -PassThru
        $tsfRegOk = ($rp.ExitCode -eq 0)
        $script:TsfRegistered = $tsfRegOk
        try {
            $script:OrigLangList = Get-WinUserLanguageList
            $new = New-WinUserLanguageList ja-JP
            $new[0].InputMethodTips.Clear()
            $new[0].InputMethodTips.Add($TIP)
            # T-11I（インストーラ経路）の直後は TIP の登録解除→再登録と言語リスト復元が続くため、
            # Set-WinUserLanguageList が反映されるまで少し待って再試行する。
            for ($attempt = 1; $attempt -le 6; $attempt++) {
                Set-WinUserLanguageList -LanguageList $new -Force
                Set-WinDefaultInputMethodOverride -InputTip $TIP
                Start-Sleep -Milliseconds 800
                $langAfter = Get-WinUserLanguageList
                $tsfTipOk = $false
                foreach ($l in $langAfter) { if ($l.InputMethodTips -contains $TIP) { $tsfTipOk = $true } }
                $langDump = (($langAfter | ForEach-Object { $_.LanguageTag + ':' + ($_.InputMethodTips -join ',') }) -join ' | ')
                Diag ("TSF profile attempt=$attempt tipOk=$tsfTipOk list=[$langDump]")
                if ($tsfTipOk) { break }
            }
            $ctfTip = Test-Path -LiteralPath ("HKLM:\SOFTWARE\Microsoft\CTF\TIP\" + $CLSID)
            $inproc = ''
            try { $inproc = [string](Get-ItemProperty -LiteralPath ("HKLM:\SOFTWARE\Classes\CLSID\" + $CLSID + "\InprocServer32") -ErrorAction Stop).'(default)' } catch { }
            Diag ("TSF ctfTipKey=$ctfTip inproc=[$inproc]")
        } catch { Diag ("TSF language profile error: " + $_) }
        Diag ("TSF regOk=$tsfRegOk tipOk=$tsfTipOk")

        # TSF プロセス（notepad）に実モデルのローカルエンドポイントを環境変数で渡す
        $env:TSUZURI_ENDPOINT = "http://127.0.0.1:$port2"
        $env:TSUZURI_MODEL = 'zenz-v3.2-small-tsuzuri-typo'
        $env:TSUZURI_PROMPT_FORMAT = 'jinen_zenz'
        $env:TSUZURI_LEARNING_ENABLED = 'false'
        $env:TSUZURI_SIDECAR_ENABLED = 'false'
        Remove-Item -Path 'Env:TSUZURI_CONFIG' -ErrorAction SilentlyContinue

        $np = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\notepad.exe') -PassThru
        $script:Notepad = $np
        $swNp = [System.Diagnostics.Stopwatch]::StartNew()
        while ($np.MainWindowHandle -eq [IntPtr]::Zero -and $swNp.Elapsed.TotalSeconds -lt 12) { $np.Refresh(); Pump-Ms 150 }
        if ($np.MainWindowHandle -eq [IntPtr]::Zero) { throw 'メモ帳のウィンドウが現れない' }
        Pump-Ms 400
        $fgOk = Focus-Window -Hwnd $np.MainWindowHandle
        Diag ("notepad pid=" + $np.Id + " fg=" + $fgOk)
        for ($k = 0; $k -lt 25; $k++) {
            $tsfNotepadLoaded = Get-ModuleLoaded -ProcessName 'notepad' -ModuleName $tsfDllName
            if ($tsfNotepadLoaded) { break }
            Start-Sleep -Milliseconds 200
        }
        Pump-Ms 300

        function Clear-Notepad {
            Send-VkTap -Vk 0x41 -Modifiers @(0x11); Pump-Ms 100
            Send-VkTap -Vk 0x2E; Pump-Ms 120
        }
        function Read-Notepad {
            return [T11Native]::GetEditText($np.MainWindowHandle)
        }

        # nihongo + Enter → 日本語
        Clear-Notepad
        [void](Focus-Window -Hwnd $np.MainWindowHandle)
        Send-TextVk 'nihongo'
        Pump-Ms 300
        $swTsf1 = [System.Diagnostics.Stopwatch]::StartNew()
        Send-VkTap -Vk 0x0D
        $tsfOk1 = Wait-Condition -Condition { ((Read-Notepad) -ceq '日本語') } -TimeoutMs 10000
        $swTsf1.Stop()
        $tsfOut1 = Read-Notepad
        $tsfMs1 = $swTsf1.Elapsed.TotalMilliseconds
        Save-Screenshot -Name 't11-tsf-converted.png'
        Diag ("TSF nihongo: ok=$tsfOk1 text=[$tsfOut1] ms=" + [Math]::Round($tsfMs1, 1))
        $tsfM1 = Get-MetricsSnapshot -Url "http://127.0.0.1:$port2/metrics" -SavePath (Join-Path $script:OutDir 't11-tsf-metrics-after1.txt')

        # ashita + Enter → 明日
        Clear-Notepad
        [void](Focus-Window -Hwnd $np.MainWindowHandle)
        Send-TextVk 'ashita'
        Pump-Ms 300
        $swTsf2 = [System.Diagnostics.Stopwatch]::StartNew()
        Send-VkTap -Vk 0x0D
        $tsfOk2 = Wait-Condition -Condition { ((Read-Notepad) -ceq '明日') } -TimeoutMs 10000
        $swTsf2.Stop()
        $tsfOut2 = Read-Notepad
        $tsfMs2 = $swTsf2.Elapsed.TotalMilliseconds
        Diag ("TSF ashita: ok=$tsfOk2 text=[$tsfOut2] ms=" + [Math]::Round($tsfMs2, 1))
        $tsfM2 = Get-MetricsSnapshot -Url "http://127.0.0.1:$port2/metrics" -SavePath (Join-Path $script:OutDir 't11-tsf-metrics-after2.txt')
    } catch {
        $tsfErr = $_.Exception.Message + ' @ ' + $_.InvocationInfo.PositionMessage
        Diag ("TSF stage exception: " + $tsfErr)
    } finally {
        # TSF 後片付け（言語リスト復元・解除・notepad・llama-server 停止）
        try { if ($script:Notepad -and -not $script:Notepad.HasExited) { Stop-Process -Id $script:Notepad.Id -Force -ErrorAction SilentlyContinue } } catch { }
        $script:Notepad = $null
        Pump-Ms 300
        if ($script:TsfRegistered) {
            try {
                $reg = Join-Path $env:WINDIR 'System32\regsvr32.exe'
                $null = Start-Process -FilePath $reg -ArgumentList @('/s', '/u', ('"' + $tsfDll + '"')) -Wait -PassThru
                Diag 'TSF DLL unregistered'
            } catch { Diag ("TSF unregister err: " + $_) }
            $script:TsfRegistered = $false
        }
        try { if ($script:OrigLangList) { Set-WinUserLanguageList -LanguageList $script:OrigLangList -Force; Diag 'language list restored' } } catch { Diag ("lang restore err: " + $_) }
        try { Set-WinDefaultInputMethodOverride -InputTip '' } catch { }
        $script:OrigLangList = $null
        try {
            if ($script:TsfLlama -and -not $script:TsfLlama.HasExited) {
                Stop-Process -Id $script:TsfLlama.Id -Force -ErrorAction SilentlyContinue
                Diag 'TSF llama-server stopped'
            }
        } catch { }
        $script:TsfLlama = $null
        foreach ($n in @('TSUZURI_ENDPOINT', 'TSUZURI_MODEL', 'TSUZURI_PROMPT_FORMAT', 'TSUZURI_LEARNING_ENABLED', 'TSUZURI_SIDECAR_ENABLED')) {
            Remove-Item -Path ("Env:" + $n) -ErrorAction SilentlyContinue
        }
    }

    Add-Check -Id 'T-11-11' -Case 'TSF: DLL を regsvr32 で登録し、ja-JP の入力プロファイルに Tsuzuri TIP を設定できる' `
        -Pass ($tsfRegOk -and $tsfTipOk) `
        -Expected 'regsvr32 exit 0、InputMethodTips に Tsuzuri TIP' `
        -Actual ("regOk=$tsfRegOk tipOk=$tsfTipOk " + $tsfErr)
    Add-Check -Id 'T-11-12' -Case 'TSF: メモ帳で nihongo + Enter → 実モデルで「日本語」が確定する（notepad に tsuzuri_tsf.dll ロード）' `
        -Pass ($tsfNotepadLoaded -and $tsfOk1 -and ($tsfOut1 -ceq '日本語')) `
        -Expected 'tsuzuri_tsf.dll ロード・edit=[日本語]' `
        -Actual ("loaded=$tsfNotepadLoaded edit=[$tsfOut1] enterToCommitMs=" + [Math]::Round($tsfMs1, 1) + " err=" + $tsfErr)
    Add-Check -Id 'T-11-13' -Case 'TSF: メモ帳で ashita + Enter → 実モデルで「明日」が確定する' `
        -Pass ($tsfOk2 -and ($tsfOut2 -ceq '明日')) `
        -Expected 'edit=[明日]' `
        -Actual ("edit=[$tsfOut2] enterToCommitMs=" + [Math]::Round($tsfMs2, 1) + " err=" + $tsfErr)
    $tsfMetricsSeen = ($null -ne $tsfM0 -and $null -ne $tsfM1 -and $null -ne $tsfM2 -and $tsfM0.Ok -and $tsfM1.Ok -and $tsfM2.Ok)
    $tsfMetricsUp = ($tsfMetricsSeen -and ($tsfM1.PromptTokens -gt $tsfM0.PromptTokens) -and ($tsfM2.PromptTokens -gt $tsfM1.PromptTokens))
    $tsfLlamaLog = Strip-Ansi (Read-SharedText -Path (Join-Path $script:OutDir 'tsf-llama.stderr.log'))
    $tsfInferLog = ($tsfLlamaLog -match 'prompt eval time|slot\s+launch_slot_|print_timing')
    Add-Check -Id 'T-11-14' -Case 'TSF 経由の変換で llama-server の metrics が増加し、llama-server の推論ログが残る（実モデルへ届いた証跡）' `
        -Pass ($tsfMetricsUp -and $tsfLlamaStarted -and $tsfInferLog) `
        -Expected 'TSF の 2 回の変換で prompt_tokens_total が単調増加、tsf-llama.stderr.log に推論ログ' `
        -Actual ("llamaReady=$tsfLlamaStarted metricsSeen=$tsfMetricsSeen promptTokens=" +
            $(if ($tsfMetricsSeen) { "$($tsfM0.PromptTokens) -> $($tsfM1.PromptTokens) -> $($tsfM2.PromptTokens)" } else { 'n/a' }) +
            " inferLog=$tsfInferLog")
}

# --- T-11-16 生ログ・trace の保存 ---
$traceTxt = Read-SharedText -Path $script:TracePath
$hasHookKey = $traceTxt.Contains('"event":"hook_key"')
$hasSendInput = $traceTxt.Contains('"event":"send_input"')
$metricsSaved = (Test-Path -LiteralPath (Join-Path $script:OutDir 't11-metrics-before.txt')) -and
                (Test-Path -LiteralPath (Join-Path $script:OutDir 't11-metrics-after1.txt')) -and
                (Test-Path -LiteralPath (Join-Path $script:OutDir 't11-metrics-after2.txt')) -and
                (Test-Path -LiteralPath (Join-Path $script:OutDir 't11-v1-models.json'))
$shotOk = Test-Path -LiteralPath (Join-Path $script:OutDir 't11-converted.png')
Add-Check -Id 'T-11-16' -Case '生ログ・trace・metrics・スクリーンショットが保存されている（hook_key / send_input、metrics、v1/models、変換画面）' `
    -Pass ($hasHookKey -and $hasSendInput -and $metricsSaved -and $shotOk) `
    -Expected 'trace に hook_key と send_input、metrics/v1-models の保存、t11-converted.png' `
    -Actual ("hookKey=$hasHookKey sendInput=$hasSendInput metricsSaved=$metricsSaved screenshot=$shotOk traceBytes=$($traceTxt.Length)")

} else {
    Diag '前提チェックに失敗したため、本体のテストは実行しません'
    foreach ($id in @('T-11-02', 'T-11-03', 'T-11-04', 'T-11-05', 'T-11-06', 'T-11-07', 'T-11-08', 'T-11-09', 'T-11-10', 'T-11-11', 'T-11-12', 'T-11-13', 'T-11-14', 'T-11-15', 'T-11-16')) {
        Add-Case -Id $id -Case '前提チェック失敗のため未実行' -Status 'FAIL' -Actual 'prerequisite failed'
    }
}

} finally {
    # プロセスハンドル
    try { if ($script:ImeHandle -ne [IntPtr]::Zero) { [T11Native]::CloseProcessHandle($script:ImeHandle); $script:ImeHandle = [IntPtr]::Zero } } catch { }
    # エディタ
    try { if ($script:EditorForm) { $script:EditorForm.Close(); $script:EditorForm.Dispose() } } catch { }
    # notepad / テストプロセス
    try { if ($script:Notepad -and -not $script:Notepad.HasExited) { Stop-Process -Id $script:Notepad.Id -Force -ErrorAction SilentlyContinue } } catch { }
    try { if ($script:Ime -and -not $script:Ime.HasExited) { Stop-Process -Id $script:Ime.Id -Force -ErrorAction SilentlyContinue } } catch { }
    if ($script:SidecarPid -gt 0) {
        try { $p = Get-Process -Id $script:SidecarPid -ErrorAction SilentlyContinue; if ($p) { Stop-Process -Id $script:SidecarPid -Force -ErrorAction SilentlyContinue } } catch { }
    }
    try {
        if ($script:TsfLlama -and -not $script:TsfLlama.HasExited) { Stop-Process -Id $script:TsfLlama.Id -Force -ErrorAction SilentlyContinue }
    } catch { }
    # TSF 登録解除・言語復元（例外等で残った場合の保険）
    if ($script:TsfRegistered) {
        try {
            if ($TsfDllPath -and (Test-Path -LiteralPath $TsfDllPath)) {
                $reg = Join-Path $env:WINDIR 'System32\regsvr32.exe'
                $null = Start-Process -FilePath $reg -ArgumentList @('/s', '/u', ('"' + (Resolve-Path -LiteralPath $TsfDllPath).Path + '"')) -Wait -PassThru
            }
        } catch { }
    }
    try { if ($script:OrigLangList) { Set-WinUserLanguageList -LanguageList $script:OrigLangList -Force } } catch { }
    try { Set-WinDefaultInputMethodOverride -InputTip '' } catch { }
    # 既定設定・学習辞書の復元
    try {
        if ($script:DefaultConfigBackup -and (Test-Path -LiteralPath $script:DefaultConfigBackup)) {
            $dir = Split-Path -Parent $script:DefaultConfigPath
            if ($dir -and -not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
            Copy-Item -LiteralPath $script:DefaultConfigBackup -Destination $script:DefaultConfigPath -Force
            Remove-Item -LiteralPath $script:DefaultConfigBackup -Force -ErrorAction SilentlyContinue
            Diag '既存の tsuzuri.toml を復元しました'
        }
        if ($script:LearningBackup -and (Test-Path -LiteralPath $script:LearningBackup)) {
            $dir2 = Split-Path -Parent $script:LearningPath
            if ($dir2 -and -not (Test-Path -LiteralPath $dir2)) { New-Item -ItemType Directory -Path $dir2 -Force | Out-Null }
            Copy-Item -LiteralPath $script:LearningBackup -Destination $script:LearningPath -Force
            Remove-Item -LiteralPath $script:LearningBackup -Force -ErrorAction SilentlyContinue
        }
    } catch { Diag ("restore failed: " + $_) }
}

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
    Timestamp     = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
    ExePath       = $script:Exe
    SidecarBinary = $script:Sidecar
    ModelPath     = $script:Model
    ModelSha256   = $ModelSha256
    LlamaTag      = $LlamaTag
    LlamaZipSha256 = $LlamaZipSha256
    Commit        = $env:GITHUB_SHA
    Summary       = [pscustomobject]@{ Total = $script:Results.Count; Pass = $passCount; Fail = $failCount; Skip = $skipCount }
    Results       = $script:Results.ToArray()
}
[System.IO.File]::WriteAllText($jsonPath, ($meta | ConvertTo-Json -Depth 6), (New-Object System.Text.UTF8Encoding($false)))

$md = @()
$md += '# Tsuzuri 実モデル E2E 結果（Windows 実機 T-11）'
$md += ''
$md += "- 実行日時: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
$md += "- 環境: $($env:COMPUTERNAME) / user=$($env:USERNAME) / PowerShell $($PSVersionTable.PSVersion)"
$md += "- EXE: $($script:Exe) / commit: $($env:GITHUB_SHA)"
$md += "- llama.cpp: $LlamaTag（zip sha256=$LlamaZipSha256）"
$md += "- モデル: $($script:Model)（sha256=$ModelSha256）"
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
Write-Host ("T-11 E2E: {0} 件中 PASS {1} / FAIL {2} / SKIP {3}" -f $script:Results.Count, $passCount, $failCount, $skipCount)
Write-Host ("report: " + $reportPath)
if ($failCount -gt 0) { exit 1 } else { exit 0 }
