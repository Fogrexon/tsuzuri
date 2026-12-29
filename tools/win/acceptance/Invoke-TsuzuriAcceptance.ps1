<#
.SYNOPSIS
  Tsuzuri（つづり）受入テスト T-01〜T-06 / T-08 を Windows 実機で自動実行する。

.DESCRIPTION
  tsuzuri-win.exe を試験用の注入受理モード（--test-accept-injected）で起動し、
  テスト用エディタ（WinForms）・メモ帳・Edge にキーを送って、確定文字列と
  stderr のプレエディット表示を検査する。T-07（キー取りこぼし）は
  tools/win/keydrop/Invoke-KeyDropTest.ps1 が担当する。

  実行前に build した tsuzuri-win.exe のパスを -ExePath で渡すこと。
  既定では学習辞書を無効（TSUZURI_LEARNING_ENABLED=false）にして候補順を固定する。
  Windows PowerShell 5.1 + STA を想定（powershell.exe -STA -File ...）。

  結果は OutDir の results.csv / results.json に出す。終了コードは
  FAIL が 1 件でもあれば 1、無ければ 0。
#>
#Requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [string]$OutDir = '',
    [ValidateRange(1, 500)][int]$KeyDelayMs = 25,
    [ValidateRange(500, 60000)][int]$WaitTimeoutMs = 5000,
    [switch]$SkipNotepad,
    [switch]$SkipBrowser
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot 'results' }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$script:OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$script:Exe = (Resolve-Path -LiteralPath $ExePath).Path
$script:KeyDelayMs = $KeyDelayMs
$script:WaitTimeoutMs = $WaitTimeoutMs

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$script:NativeSource = @'
using System;
using System.Runtime.InteropServices;

public class AccNative
{
    public const uint INPUT_KEYBOARD = 1;
    public const uint KEYEVENTF_KEYUP = 0x0002;
    public const uint KEYEVENTF_UNICODE = 0x0004;
    public const ushort VK_SHIFT = 0x10;
    public const ushort VK_CONTROL = 0x11;

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    public struct HARDWAREINPUT { public uint uMsg; public ushort wParamL; public ushort wParamH; }

    [StructLayout(LayoutKind.Explicit)]
    public struct InputUnion
    {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
        [FieldOffset(0)] public HARDWAREINPUT hi;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct INPUT { public uint type; public InputUnion U; }

    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);

    [DllImport("user32.dll")]
    public static extern short VkKeyScan(char ch);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern IntPtr GetForegroundWindow();

    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr LoadKeyboardLayoutW(string pwszKLID, uint flags);

    [DllImport("user32.dll")]
    public static extern IntPtr ActivateKeyboardLayout(IntPtr hkl, uint flags);

    [DllImport("user32.dll")]
    public static extern IntPtr GetKeyboardLayout(uint idThread);

    [DllImport("user32.dll")]
    public static extern bool UnloadKeyboardLayout(IntPtr hkl);

    [DllImport("user32.dll")]
    public static extern uint MapVirtualKeyExW(uint uCode, uint uMapType, IntPtr hkl);

    [DllImport("user32.dll", SetLastError = false)]
    public static extern int ToUnicodeEx(uint wVirtKey, uint wScanCode, byte[] lpKeyState, [Out] char[] pwszBuff, int cchBuff, uint wFlags, IntPtr dwhkl);

    [DllImport("user32.dll")]
    public static extern int GetKeyboardLayoutList(int nBuff, [Out] IntPtr[] lpList);

    public static string ProbeToUnicode(IntPtr hkl, uint vk, bool shift)
    {
        byte[] ks = new byte[256];
        if (shift) { ks[0x10] = 0x80; ks[0xA0] = 0x80; }
        uint scan = MapVirtualKeyExW(vk, 0, hkl);
        char[] buf = new char[8];
        int ret = ToUnicodeEx(vk, scan, ks, buf, 8, 4, hkl);
        string r = ret < 0 ? "dead" : (ret == 0 ? "none" : new string(buf, 0, ret));
        return "vk=0x" + vk.ToString("X2") + " shift=" + shift + " scan=0x" + scan.ToString("X2") + " ret=" + ret + " -> [" + r + "]";
    }

    public static INPUT VirtualKey(ushort vk, bool keyUp)
    {
        INPUT input = new INPUT();
        input.type = INPUT_KEYBOARD;
        input.U.ki.wVk = vk;
        input.U.ki.wScan = 0;
        input.U.ki.dwFlags = keyUp ? KEYEVENTF_KEYUP : 0;
        input.U.ki.time = 0;
        input.U.ki.dwExtraInfo = IntPtr.Zero;
        return input;
    }

    public static INPUT UnicodeKey(char c, bool keyUp)
    {
        INPUT input = new INPUT();
        input.type = INPUT_KEYBOARD;
        input.U.ki.wVk = 0;
        input.U.ki.wScan = (ushort)c;
        input.U.ki.dwFlags = KEYEVENTF_UNICODE | (keyUp ? KEYEVENTF_KEYUP : 0);
        input.U.ki.time = 0;
        input.U.ki.dwExtraInfo = IntPtr.Zero;
        return input;
    }
}
'@
if (-not ('AccNative' -as [type])) {
    Add-Type -TypeDefinition $script:NativeSource -Language CSharp
}
$script:InputSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][AccNative+INPUT])

# ---------------------------------------------------------------------------
# 結果
# ---------------------------------------------------------------------------

$script:Results = New-Object System.Collections.Generic.List[object]

function Add-Case {
    param(
        [string]$Id, [string]$Case, [string]$Status,
        [string]$Expected = '', [string]$Actual = '', [string]$Detail = ''
    )
    $row = [pscustomobject]@{
        Timestamp = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
        Id        = $Id
        Case      = $Case
        Status    = $Status
        Expected  = $Expected
        Actual    = $Actual
        Detail    = $Detail
    }
    $script:Results.Add($row)
    $color = 'Gray'
    if ($Status -eq 'PASS') { $color = 'Green' }
    elseif ($Status -eq 'FAIL') { $color = 'Red' }
    Write-Host ("[{0}] {1} {2}" -f $Status, $Id, $Case) -ForegroundColor $color
    if ($Status -ne 'PASS') {
        Write-Host ("       expected='{0}' actual='{1}' {2}" -f $Expected, $Actual, $Detail)
    }
}

function Add-Check {
    param(
        [string]$Id, [string]$Case, [bool]$Pass,
        [string]$Expected = '', [string]$Actual = '', [string]$Detail = ''
    )
    $status = 'FAIL'
    if ($Pass) { $status = 'PASS' }
    Add-Case -Id $Id -Case $Case -Status $status -Expected $Expected -Actual $Actual -Detail $Detail
}

# ---------------------------------------------------------------------------
# メッセージポンプ・キー送出
# ---------------------------------------------------------------------------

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
    $ev = [AccNative]::VirtualKey([uint16]$Vk, [bool]$Up)
    $arr = New-Object 'AccNative+INPUT[]' 1
    $arr[0] = $ev
    return [int][AccNative]::SendInput(1, $arr, $script:InputSize)
}

function Send-VkTap {
    <#
      1 キー分。修飾キーは別の SendInput にして状態が反映されるのを待つ。
      -Modifiers は VK の配列（例: Shift=0x10, Ctrl=0x11）。指定した順に押し、逆順に離す。
    #>
    param([int]$Vk, [int[]]$Modifiers = @(), [int]$HoldMs = 30)
    foreach ($m in $Modifiers) { [void](Send-RawVk -Vk $m); Pump-Ms 20 }
    [void](Send-RawVk -Vk $Vk)
    Pump-Ms $HoldMs
    [void](Send-RawVk -Vk $Vk -Up)
    for ($i = $Modifiers.Count - 1; $i -ge 0; $i--) {
        [void](Send-RawVk -Vk $Modifiers[$i] -Up)
        Pump-Ms 15
    }
    Pump-Ms 20
}

function Send-Char {
    param([char]$Ch)
    $scan = [int][AccNative]::VkKeyScan($Ch)
    if ($scan -lt 0) {
        $arr = New-Object 'AccNative+INPUT[]' 2
        $arr[0] = [AccNative]::UnicodeKey($Ch, $false)
        $arr[1] = [AccNative]::UnicodeKey($Ch, $true)
        [void][AccNative]::SendInput(2, $arr, $script:InputSize)
        Pump-Ms $script:KeyDelayMs
        return
    }
    $vk = $scan -band 0xFF
    $needsShift = ((($scan -shr 8) -band 0x01) -eq 1)
    if ($needsShift) {
        Send-VkTap -Vk $vk -Modifiers @(0x10)
    }
    else {
        Send-VkTap -Vk $vk
    }
    Pump-Ms $script:KeyDelayMs
}

function Send-Text {
    param([string]$Text)
    foreach ($ch in $Text.ToCharArray()) { Send-Char -Ch $ch }
}

# ---------------------------------------------------------------------------
# エディタ
# ---------------------------------------------------------------------------

$script:Form = New-Object System.Windows.Forms.Form
$script:Form.Text = 'Tsuzuri Acceptance Editor'
$script:Form.Width = 900
$script:Form.Height = 300
$script:Form.StartPosition = 'CenterScreen'
$script:Form.TopMost = $true

$script:Box = New-Object System.Windows.Forms.TextBox
$script:Box.Multiline = $true
$script:Box.ScrollBars = 'Vertical'
$script:Box.Dock = 'Fill'
$script:Box.Font = New-Object System.Drawing.Font('Consolas', 12)
$script:Box.WordWrap = $false
$script:Box.AcceptsReturn = $false
$script:Box.AcceptsTab = $false
[void]$script:Form.Controls.Add($script:Box)

$script:Form.Show()
$script:Form.Activate()
[void]$script:Box.Focus()
Pump-Ms 300

function Focus-Editor {
    for ($attempt = 1; $attempt -le 4; $attempt++) {
        [void][AccNative]::ShowWindow($script:Form.Handle, 5)
        [void][AccNative]::SetForegroundWindow($script:Form.Handle)
        $script:Form.Activate()
        [void]$script:Box.Focus()
        Pump-Ms 100
        if ([AccNative]::GetForegroundWindow() -eq $script:Form.Handle) { return }
        # Alt を軽く押すと前景ロックが外れることがある（既知の回避策）
        [void](Send-RawVk -Vk 0x12)
        Pump-Ms 20
        [void](Send-RawVk -Vk 0x12 -Up)
        Pump-Ms 50
    }
    $fg = [AccNative]::GetForegroundWindow()
    throw ("エディタを前面にできません (foreground=0x{0:x})" -f $fg.ToInt64())
}

function Wait-Condition {
    param([scriptblock]$Condition, [int]$TimeoutMs = 0)
    if ($TimeoutMs -le 0) { $TimeoutMs = $script:WaitTimeoutMs }
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $TimeoutMs) {
        Pump-Ms 30
        if (& $Condition) { return $true }
    }
    return [bool](& $Condition)
}

function Reset-Editor {
    $script:Box.Clear()
    Focus-Editor
    Pump-Ms 60
}

# ---------------------------------------------------------------------------
# ログファイル（共有読み取り）
# ---------------------------------------------------------------------------

$script:TracePath = Join-Path $script:OutDir 'tsuzuri-trace.jsonl'
$script:ErrPath = Join-Path $script:OutDir 'tsuzuri-stderr.log'
$script:OutLogPath = Join-Path $script:OutDir 'tsuzuri-stdout.log'
$script:ErrOffset = 0

function Read-SharedText {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return '' }
    $fs = [System.IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite')
    try {
        $sr = New-Object System.IO.StreamReader($fs, [System.Text.Encoding]::UTF8)
        return $sr.ReadToEnd()
    }
    finally {
        $fs.Dispose()
    }
}

function Sync-Stderr {
    $script:ErrOffset = (Read-SharedText -Path $script:ErrPath).Length
}

function Wait-StderrMatch {
    param([string]$Pattern, [int]$TimeoutMs = 0)
    if ($TimeoutMs -le 0) { $TimeoutMs = $script:WaitTimeoutMs }
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $TimeoutMs) {
        Pump-Ms 30
        $txt = Read-SharedText -Path $script:ErrPath
        if ($txt.Length -gt $script:ErrOffset) {
            $chunk = $txt.Substring($script:ErrOffset)
            if ($chunk -match $Pattern) {
                $script:ErrOffset = $txt.Length
                return $true
            }
        }
    }
    $txt = Read-SharedText -Path $script:ErrPath
    if ($txt.Length -gt $script:ErrOffset) {
        $chunk = $txt.Substring($script:ErrOffset)
        $script:ErrOffset = $txt.Length
        if ($chunk -match $Pattern) { return $true }
    }
    return $false
}

function Wait-StderrLiteral {
    param([string]$Text, [int]$TimeoutMs = 0)
    return (Wait-StderrMatch -Pattern ([regex]::Escape($Text)) -TimeoutMs $TimeoutMs)
}

function Get-StderrChunk {
    $txt = Read-SharedText -Path $script:ErrPath
    if ($txt.Length -le $script:ErrOffset) { return '' }
    $chunk = $txt.Substring($script:ErrOffset)
    $script:ErrOffset = $txt.Length
    return $chunk
}

# ---------------------------------------------------------------------------
# IME プロセス
# ---------------------------------------------------------------------------

$env:TSUZURI_LEARNING_ENABLED = 'false'
foreach ($name in @('TSUZURI_ENDPOINT', 'TSUZURI_MODEL', 'TSUZURI_PROMPT_FORMAT', 'TSUZURI_ENTER_BEHAVIOR', 'TSUZURI_CONFIG')) {
    Remove-Item -Path ("Env:" + $name) -ErrorAction SilentlyContinue
}

Remove-Item -LiteralPath $script:TracePath, $script:ErrPath, $script:OutLogPath -ErrorAction SilentlyContinue

function Start-Tsuzuri {
    param([string[]]$ExtraArgs = @(), [string]$TracePath = $script:TracePath)
    $argList = @('--test-accept-injected', '--test-trace-log', $TracePath) + $ExtraArgs
    $joined = ($argList | ForEach-Object {
            if ($_ -match '\s') { '"' + $_ + '"' } else { $_ }
        }) -join ' '
    $proc = Start-Process -FilePath $script:Exe -ArgumentList $joined `
        -RedirectStandardOutput $script:OutLogPath -RedirectStandardError $script:ErrPath `
        -PassThru -WindowStyle Hidden
    return $proc
}

function Stop-Tsuzuri {
    param($Process)
    if ($Process -and -not $Process.HasExited) {
        Stop-Process -Id $Process.Id -Force -ErrorAction SilentlyContinue
    }
    Get-Process -Name 'tsuzuri-win' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
}

# ---------------------------------------------------------------------------
# シミュレータ（--sim）実行
# ---------------------------------------------------------------------------

function Invoke-TsuzuriSim {
    param([string]$Line)
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $script:Exe
    $psi.Arguments = '--sim'
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
    $p = [System.Diagnostics.Process]::Start($psi)
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $errTask = $p.StandardError.ReadToEndAsync()
    $p.StandardInput.Write($Line + "`n")
    $p.StandardInput.Close()
    $p.WaitForExit()
    return [pscustomobject]@{
        StdOut   = $outTask.Result
        StdErr   = $errTask.Result
        ExitCode = $p.ExitCode
    }
}

# ---------------------------------------------------------------------------
# テスト本体
# ---------------------------------------------------------------------------

$script:FailCount = 0
$script:Ime = $null
$script:LastErrMatch = ''

function Reset-State {
    # 未確定を消す: Converting→RAW→clear / Composing→RAW→clear（2 回で空になる）
    Send-VkTap -Vk 0x1B
    Send-VkTap -Vk 0x1B
    Pump-Ms 60
    Reset-Editor
    Sync-Stderr
}

# --- 起動 ---
Get-Process -Name 'tsuzuri-win' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300
$script:Ime = Start-Tsuzuri
Start-Sleep -Milliseconds 500
Pump-Ms 500
Add-Check -Id 'T-01' -Case '起動・常駐（プロセスが生きている）' -Pass (-not $script:Ime.HasExited) -Expected 'running' -Actual ("HasExited=" + $script:Ime.HasExited)

# --- フックが注入を受理している（trace が伸びる） ---
Reset-State
Send-Text 'ka'
$hookOk = Wait-StderrLiteral -Text '[Tsuzuri:あ]' -TimeoutMs 2000
$traceLen = 0
if (Test-Path -LiteralPath $script:TracePath) { $traceLen = (Get-Item -LiteralPath $script:TracePath).Length }
Add-Check -Id 'T-01' -Case 'フック導入（注入キーをフックが受ける）' -Pass ($hookOk -and $traceLen -gt 0) -Expected 'stderr に [Tsuzuri:あ] と trace 行' -Actual ("stderr=$hookOk traceBytes=$traceLen")
Reset-State

# ---------------------------------------------------------------------------
# T-02 ローマ字→ひらがな基本変換（Shift+Enter でひらがな確定）
# ---------------------------------------------------------------------------

$basicCases = @(
    @{ Romaji = 'nihongo'; Hiragana = 'にほんご' },
    @{ Romaji = 'konnnichiha'; Hiragana = 'こんにちは' },
    @{ Romaji = 'shinbun'; Hiragana = 'しんぶん' },
    @{ Romaji = 'gakkou'; Hiragana = 'がっこう' },
    @{ Romaji = 'yatta'; Hiragana = 'やった' },
    @{ Romaji = 'zasshi'; Hiragana = 'ざっし' },
    @{ Romaji = 'kippu'; Hiragana = 'きっぷ' },
    @{ Romaji = 'kya'; Hiragana = 'きゃ' },
    @{ Romaji = 'kiya'; Hiragana = 'きや' },
    @{ Romaji = 'wo'; Hiragana = 'を' },
    @{ Romaji = 'tou'; Hiragana = 'とう' },
    @{ Romaji = 'sakura'; Hiragana = 'さくら' },
    @{ Romaji = 'hon'; Hiragana = 'ほん' },
    @{ Romaji = 'yama'; Hiragana = 'やま' },
    @{ Romaji = 'kawa'; Hiragana = 'かわ' },
    @{ Romaji = 'umi'; Hiragana = 'うみ' },
    @{ Romaji = 'sora'; Hiragana = 'そら' },
    @{ Romaji = 'hito'; Hiragana = 'ひと' },
    @{ Romaji = 'machi'; Hiragana = 'まち' },
    @{ Romaji = 'kanji'; Hiragana = 'かんじ' }
)
$basicPass = 0
foreach ($c in $basicCases) {
    Reset-State
    Send-Text $c.Romaji
    Send-VkTap -Vk 0x0D -Modifiers @(0x10)   # Shift+Enter = ひらがなのまま確定
    $exp = [string]$c.Hiragana
    $ok = Wait-Condition -Condition { $script:Box.Text -ceq $exp } -TimeoutMs 2000
    if ($ok) { $basicPass++ }
    Add-Check -Id 'T-02' -Case ("{0} → {1}" -f $c.Romaji, $exp) -Pass $ok -Expected $exp -Actual $script:Box.Text
}
Add-Case -Id 'T-02' -Case '基本変換 20 例の合計' -Status $(if ($basicPass -eq $basicCases.Count) { 'PASS' } else { 'FAIL' }) -Expected ("{0}/{0}" -f $basicCases.Count) -Actual ("{0}/{1}" -f $basicPass, $basicCases.Count)

# 未知の並びでも必ず何か返る
Reset-State
Send-Text 'qzxjv'
Send-VkTap -Vk 0x0D -Modifiers @(0x10)
$nonEmpty = Wait-Condition -Condition { $script:Box.Text.Length -gt 0 } -TimeoutMs 2000
Add-Check -Id 'T-02' -Case '未知の並びでも出力が出る (qzxjv)' -Pass $nonEmpty -Expected '非空' -Actual $script:Box.Text

# ---------------------------------------------------------------------------
# T-03 候補 3 つ・Tab / ↑↓ 切替
# ---------------------------------------------------------------------------

Reset-State
Send-Text 'nihongo'
$dpOk = Wait-StderrMatch -Pattern '\(Tab/↑↓: \[1:[^\]]+\] 2:[^ ]+ 3:[^\]]+\)' -TimeoutMs 2000
Add-Check -Id 'T-03' -Case '構成中: 候補が 3 つ表示される' -Pass $dpOk -Expected '(Tab/↑↓: [1:..] 2:.. 3:..)' -Actual (Get-StderrChunk)

Send-VkTap -Vk 0x20   # Space → 変換開始
$cand1 = Wait-StderrLiteral -Text '[1:日本語] 2:にほんご 3:ニホンゴ' -TimeoutMs 2000
Add-Check -Id 'T-03' -Case '変換候補 3 つ（先頭が選択）' -Pass $cand1 -Expected '[1:日本語] 2:にほんご 3:ニホンゴ' -Actual (Get-StderrChunk)

Send-VkTap -Vk 0x09   # Tab → 2 番目
$tab1 = Wait-StderrLiteral -Text '1:日本語 [2:にほんご] 3:ニホンゴ'
Add-Check -Id 'T-03' -Case 'Tab で次へ (2 番目)' -Pass $tab1 -Expected '1:日本語 [2:にほんご] 3:ニホンゴ' -Actual (Get-StderrChunk)

Send-VkTap -Vk 0x09   # Tab → 3 番目
$tab2 = Wait-StderrLiteral -Text '1:日本語 2:にほんご [3:ニホンゴ]'
Add-Check -Id 'T-03' -Case 'Tab で次へ (3 番目)' -Pass $tab2 -Expected '1:日本語 2:にほんご [3:ニホンゴ]' -Actual (Get-StderrChunk)

Send-VkTap -Vk 0x09   # Tab → 先頭へ巡回
$tab3 = Wait-StderrLiteral -Text '[1:日本語] 2:にほんご 3:ニホンゴ'
Add-Check -Id 'T-03' -Case 'Tab で巡回して先頭へ' -Pass $tab3 -Expected '[1:日本語] 2:にほんご 3:ニホンゴ' -Actual (Get-StderrChunk)

Send-VkTap -Vk 0x0D   # Enter → 確定
$commit1 = Wait-Condition -Condition { $script:Box.Text -ceq '日本語' } -TimeoutMs 2000
Add-Check -Id 'T-03' -Case 'Tab 切替後の Enter は選択候補を確定' -Pass $commit1 -Expected '日本語' -Actual $script:Box.Text

# ↓ / ↑
Reset-State
Send-Text 'nihongo'
Send-VkTap -Vk 0x20
[void](Wait-StderrLiteral -Text '[1:日本語] 2:にほんご 3:ニホンゴ')
Send-VkTap -Vk 0x28   # Down → 2
$down1 = Wait-StderrLiteral -Text '1:日本語 [2:にほんご] 3:ニホンゴ'
Send-VkTap -Vk 0x28   # Down → 3
$down2 = Wait-StderrLiteral -Text '1:日本語 2:にほんご [3:ニホンゴ]'
Send-VkTap -Vk 0x26   # Up → 2
$up1 = Wait-StderrLiteral -Text '1:日本語 [2:にほんご] 3:ニホンゴ'
Add-Check -Id 'T-03' -Case '↓ で前進・↑ で後退' -Pass ($down1 -and $down2 -and $up1) -Expected '選択 2 → 3 → 2' -Actual (Get-StderrChunk)
Send-VkTap -Vk 0x0D
$commit2 = Wait-Condition -Condition { $script:Box.Text -ceq 'にほんご' } -TimeoutMs 2000
Add-Check -Id 'T-03' -Case '↑↓ 切替後の Enter は選択候補を確定' -Pass $commit2 -Expected 'にほんご' -Actual $script:Box.Text

# ↑ の巡回（先頭から最後へ）
Reset-State
Send-Text 'nihongo'
Send-VkTap -Vk 0x20
[void](Wait-StderrLiteral -Text '[1:日本語] 2:にほんご 3:ニホンゴ')
Send-VkTap -Vk 0x26   # Up → 3 (wrap)
$upWrap = Wait-StderrLiteral -Text '1:日本語 2:にほんご [3:ニホンゴ]'
Add-Check -Id 'T-03' -Case '↑ で先頭から末尾へ巡回' -Pass $upWrap -Expected '[3:ニホンゴ] 選択' -Actual (Get-StderrChunk)
Send-VkTap -Vk 0x0D
$commit3 = Wait-Condition -Condition { $script:Box.Text -ceq 'ニホンゴ' } -TimeoutMs 2000
Add-Check -Id 'T-03' -Case '↑→Enter は末尾候補を確定' -Pass $commit3 -Expected 'ニホンゴ' -Actual $script:Box.Text

# 構成中（変換前）の Tab / Shift+Tab による候補切替
Reset-State
Send-Text 'kya'
$comp1 = Wait-StderrLiteral -Text '(Tab/↑↓: [1:きゃ]' -TimeoutMs 2000
Send-VkTap -Vk 0x09   # Tab → 2 番目
$comp2 = Wait-StderrMatch -Pattern '\(Tab/↑↓: 1:[^ ]+ \[2:[^\]]+\] 3:[^)]+\)' -TimeoutMs 2000
Send-VkTap -Vk 0x09 -Modifiers @(0x10)   # Shift+Tab → 1 番目へ
$comp3 = Wait-StderrLiteral -Text '(Tab/↑↓: [1:きゃ]' -TimeoutMs 2000
# 選択の印 [n:...] の位置で判定する（非選択は括弧なし）
$compDetail = if ($comp1 -and $comp2 -and $comp3) { '[1]→[2]→[1]' } else { ("comp1={0} comp2={1} comp3={2}" -f $comp1, $comp2, $comp3) }
Add-Check -Id 'T-03' -Case '構成中も Tab / Shift+Tab で 3 候補を巡回' -Pass ($comp1 -and $comp2 -and $comp3) -Expected '[1]→[2]→[1]' -Actual $compDetail

# ---------------------------------------------------------------------------
# T-04 Esc で確定取消
# ---------------------------------------------------------------------------

Reset-State
Send-Text 'nihongo'
Send-VkTap -Vk 0x20   # 変換開始
[void](Wait-StderrLiteral -Text '1:日本語 2:にほんご 3:ニホンゴ')
Send-VkTap -Vk 0x1B   # Esc → 生ローマ字へ
$raw = Wait-StderrLiteral -Text '[Tsuzuri:あ:RAW] nihongo'
Add-Check -Id 'T-04' -Case '変換中の Esc で生ローマ字に戻る' -Pass $raw -Expected '[Tsuzuri:あ:RAW] nihongo' -Actual (Get-StderrChunk)
Send-VkTap -Vk 0x0D   # Enter → 生ローマ字を確定
$rawCommit = Wait-Condition -Condition { $script:Box.Text -ceq 'nihongo' } -TimeoutMs 2000
Add-Check -Id 'T-04' -Case '取消後の Enter は変換後を出さない（生ローマ字）' -Pass $rawCommit -Expected 'nihongo' -Actual $script:Box.Text

Reset-State
Send-Text 'nihongo'
Send-VkTap -Vk 0x20
[void](Wait-StderrLiteral -Text '1:日本語 2:にほんご 3:ニホンゴ')
Send-VkTap -Vk 0x1B
[void](Wait-StderrLiteral -Text '[Tsuzuri:あ:RAW] nihongo')
Send-VkTap -Vk 0x1B   # 2 回目で入力破棄
Pump-Ms 200
$emptyAfterDiscard = ($script:Box.Text -eq '')
Send-VkTap -Vk 0x0D   # 破棄後の Enter は素通し（複数行 TextBox では改行のみ）
Pump-Ms 400
$noConverted = ($script:Box.Text -notmatch '日本語|にほんご|nihongo')
$actualText = ($script:Box.Text -replace "`r", '\r' -replace "`n", '\n')
Add-Check -Id 'T-04' -Case 'Esc 2 回で入力破棄・変換後がアプリに残らない' -Pass ($emptyAfterDiscard -and $noConverted) -Expected '空（改行のみ可）' -Actual $actualText

# Backspace で Converting → Composing に戻る（読みから 1 かな削除。SPEC 5.3 / T-15 と同じ挙動）
Reset-State
Send-Text 'nihongo'
Send-VkTap -Vk 0x20
[void](Wait-StderrLiteral -Text '1:日本語 2:にほんご 3:ニホンゴ')
Send-VkTap -Vk 0x08   # Backspace → 読み「にほんご」から 1 かな削除して「にほん」で Composing
$backToComp = Wait-StderrMatch -Pattern '\[Tsuzuri:あ\] にほん(?!ご)' -TimeoutMs 2000
Add-Check -Id 'T-04' -Case '変換中の Backspace で読みから 1 かな削除・構成中に戻る' -Pass $backToComp -Expected '[Tsuzuri:あ] にほん' -Actual (Get-StderrChunk)
Send-Text 'go'        # 読みを「にほんご」に戻す
Pump-Ms 150
Send-VkTap -Vk 0x0D
$reconv = Wait-Condition -Condition { $script:Box.Text -ceq '日本語' } -TimeoutMs 2000
Add-Check -Id 'T-04' -Case 'Backspace 後に読みを追加して Enter は再変換して確定' -Pass $reconv -Expected '日本語' -Actual $script:Box.Text

# ---------------------------------------------------------------------------
# T-05 Enter 確定でアプリに日本語が出る
# ---------------------------------------------------------------------------

Reset-State
Send-Text 'nihongo'
Send-VkTap -Vk 0x0D   # Enter → エンジン変換して確定
$t05 = Wait-Condition -Condition { $script:Box.Text -ceq '日本語' } -TimeoutMs 3000
Add-Check -Id 'T-05' -Case 'テスト用エディタ: nihongo + Enter → 日本語' -Pass $t05 -Expected '日本語' -Actual $script:Box.Text

if ($SkipNotepad) {
    Add-Case -Id 'T-05' -Case 'メモ帳' -Status 'SKIP' -Detail '-SkipNotepad'
}
else {
    try {
        $np = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\notepad.exe') -PassThru
        try {
            $sw = [System.Diagnostics.Stopwatch]::StartNew()
            while ($np.MainWindowHandle -eq [IntPtr]::Zero -and $sw.Elapsed.TotalSeconds -lt 10) {
                $np.Refresh()
                Pump-Ms 100
            }
            if ($np.MainWindowHandle -eq [IntPtr]::Zero) { throw 'メモ帳のウィンドウが出ない' }
            [void][AccNative]::ShowWindow($np.MainWindowHandle, 5)
            [void][AccNative]::SetForegroundWindow($np.MainWindowHandle)
            Pump-Ms 500
            if ([AccNative]::GetForegroundWindow() -ne $np.MainWindowHandle) {
                [void](Send-RawVk -Vk 0x12); Pump-Ms 20; [void](Send-RawVk -Vk 0x12 -Up); Pump-Ms 50
                [void][AccNative]::SetForegroundWindow($np.MainWindowHandle)
                Pump-Ms 400
            }
            Send-VkTap -Vk 0x41 -Modifiers @(0x11)   # Ctrl+A
            Pump-Ms 100
            Send-VkTap -Vk 0x2E                      # Delete
            Pump-Ms 100
            Send-Text 'nihongo'
            Send-VkTap -Vk 0x0D                      # Enter
            Pump-Ms 800
            Send-VkTap -Vk 0x41 -Modifiers @(0x11)   # Ctrl+A
            Pump-Ms 100
            Send-VkTap -Vk 0x43 -Modifiers @(0x11)   # Ctrl+C
            Pump-Ms 300
            $clip = ''
            try { $clip = [System.Windows.Forms.Clipboard]::GetText() } catch { $clip = '' }
            $npText = $clip.Trim()
            Add-Check -Id 'T-05' -Case 'メモ帳: nihongo + Enter → 日本語' -Pass ($npText -ceq '日本語') -Expected '日本語' -Actual $npText
        }
        finally {
            if (-not $np.HasExited) { Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue }
            Pump-Ms 100
            Reset-Editor
        }
    }
    catch {
        Add-Case -Id 'T-05' -Case 'メモ帳' -Status 'SKIP' -Detail ("自動化不成立: " + $_.Exception.Message)
    }
}

if ($SkipBrowser) {
    Add-Case -Id 'T-05' -Case 'ブラウザ（Edge）' -Status 'SKIP' -Detail '-SkipBrowser'
}
else {
    $edge = 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
    if (-not (Test-Path -LiteralPath $edge)) {
        Add-Case -Id 'T-05' -Case 'ブラウザ（Edge）' -Status 'SKIP' -Detail 'Edge が無い'
    }
    else {
        try {
            $html = Join-Path $script:OutDir 'editor.html'
            $htmlBody = '<html><head><meta charset="utf-8"><title>TsuzuriAcceptance</title></head><body><textarea id="t" style="width:800px;height:300px" autofocus></textarea><script>window.onload=function(){document.getElementById("t").focus();}</script></body></html>'
            Set-Content -LiteralPath $html -Value $htmlBody -Encoding UTF8
            $url = ([System.Uri]$html).AbsoluteUri
            $profile = Join-Path $env:TEMP 'tsuzuri-edge-profile'
            $edgeArgs = "--new-window `"$url`" --no-first-run --no-default-browser-check --disable-sync --user-data-dir=`"$profile`""
            [void](Start-Process -FilePath $edge -ArgumentList $edgeArgs -PassThru)
            $edgeWin = $null
            $sw = [System.Diagnostics.Stopwatch]::StartNew()
            while ($sw.Elapsed.TotalSeconds -lt 15 -and -not $edgeWin) {
                Pump-Ms 300
                $edgeWin = Get-Process -Name 'msedge' -ErrorAction SilentlyContinue |
                    Where-Object { $_.MainWindowHandle -ne 0 -and $_.MainWindowTitle -match 'TsuzuriAcceptance' } |
                    Select-Object -First 1
            }
            if (-not $edgeWin) { throw 'Edge のウィンドウが見つからない' }
            [void][AccNative]::ShowWindow($edgeWin.MainWindowHandle, 5)
            [void][AccNative]::SetForegroundWindow($edgeWin.MainWindowHandle)
            Pump-Ms 800
            if ([AccNative]::GetForegroundWindow() -ne $edgeWin.MainWindowHandle) {
                [void](Send-RawVk -Vk 0x12); Pump-Ms 20; [void](Send-RawVk -Vk 0x12 -Up); Pump-Ms 50
                [void][AccNative]::SetForegroundWindow($edgeWin.MainWindowHandle)
                Pump-Ms 500
            }
            Send-Text 'nihongo'
            Send-VkTap -Vk 0x0D
            Pump-Ms 800
            Send-VkTap -Vk 0x41 -Modifiers @(0x11)   # Ctrl+A
            Pump-Ms 100
            Send-VkTap -Vk 0x43 -Modifiers @(0x11)   # Ctrl+C
            Pump-Ms 300
            $clip = ''
            try { $clip = [System.Windows.Forms.Clipboard]::GetText() } catch { $clip = '' }
            $edgeText = $clip.Trim()
            if ($edgeText -eq '') {
                Add-Case -Id 'T-05' -Case 'ブラウザ（Edge）' -Status 'SKIP' -Detail 'クリップボードが空（自動化不成立の可能性）'
            }
            else {
                Add-Check -Id 'T-05' -Case 'ブラウザ（Edge）: nihongo + Enter → 日本語' -Pass ($edgeText -ceq '日本語') -Expected '日本語' -Actual $edgeText
            }
        }
        catch {
            Add-Case -Id 'T-05' -Case 'ブラウザ（Edge）' -Status 'SKIP' -Detail ("自動化不成立: " + $_.Exception.Message)
        }
        finally {
            Get-Process -Name 'msedge' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
            Pump-Ms 200
            Reset-Editor
        }
    }
}

# VSCode
$codeCmd = Get-Command code -ErrorAction SilentlyContinue
if (-not $codeCmd) {
    Add-Case -Id 'T-05' -Case 'VSCode' -Status 'SKIP' -Detail 'runner に VSCode (code) が無い'
}
else {
    Add-Case -Id 'T-05' -Case 'VSCode' -Status 'SKIP' -Detail ("code=" + $codeCmd.Source + "（自動化は未実装）")
}

# ---------------------------------------------------------------------------
# T-06 タイポ補正の目視確認（異綴り・n/m・促音・小書き）
# ---------------------------------------------------------------------------

$typoCases = @(
    @{ Romaji = 'si'; Hiragana = 'し' },
    @{ Romaji = 'ti'; Hiragana = 'ち' },
    @{ Romaji = 'tu'; Hiragana = 'つ' },
    @{ Romaji = 'hu'; Hiragana = 'ふ' },
    @{ Romaji = 'zi'; Hiragana = 'じ' },
    @{ Romaji = 'shimbun'; Hiragana = 'しんぶん' },
    @{ Romaji = 'nihhongo'; Hiragana = 'にほんご' },
    @{ Romaji = 'nihongp'; Hiragana = 'にほんご' },
    @{ Romaji = 'arigatpu'; Hiragana = 'ありがとう' },
    @{ Romaji = 'watasih'; Hiragana = 'わたし' },
    @{ Romaji = 'nhiongo'; Hiragana = 'にほんご' },
    @{ Romaji = 'nihogno'; Hiragana = 'にほんご' }
)
$typoPass = 0
foreach ($c in $typoCases) {
    Reset-State
    Send-Text $c.Romaji
    $flagOk = Wait-StderrLiteral -Text '[? cost=' -TimeoutMs 2000
    Send-VkTap -Vk 0x0D -Modifiers @(0x10)
    $exp = [string]$c.Hiragana
    $commitOk = Wait-Condition -Condition { $script:Box.Text -ceq $exp } -TimeoutMs 2000
    if ($flagOk -and $commitOk) { $typoPass++ }
    Add-Check -Id 'T-06' -Case ("{0}: 疑わしいフラグ + {1}" -f $c.Romaji, $exp) -Pass ($flagOk -and $commitOk) -Expected ("[? cost=] / " + $exp) -Actual ("flag=$flagOk text=" + $script:Box.Text)
}
Add-Case -Id 'T-06' -Case 'タイポ補正 12 例の合計' -Status $(if ($typoPass -eq $typoCases.Count) { 'PASS' } else { 'FAIL' }) -Expected ("{0}/{0}" -f $typoCases.Count) -Actual ("{0}/{1}" -f $typoPass, $typoCases.Count)

# シミュレータでも疑わしいフラグ（PREEDIT[?]）が出ることを確認
$simTypo = Invoke-TsuzuriSim -Line 'shimbun'
$simFlag = ($simTypo.StdOut -match 'PREEDIT\[\?\]')
Add-Check -Id 'T-06' -Case 'sim: shimbun で PREEDIT[?]（疑わしい）が出る' -Pass $simFlag -Expected 'PREEDIT[?]' -Actual (($simTypo.StdOut -split "`n" | Select-Object -First 3) -join ' | ')
# ---------------------------------------------------------------------------
# T-08 英数切替
# ---------------------------------------------------------------------------

Reset-State
Send-Text 'a'
$hiraMode = Wait-StderrLiteral -Text '[Tsuzuri:あ]' -TimeoutMs 2000
Pump-Ms 200
$notLeaked = ($script:Box.Text -eq '')
Add-Check -Id 'T-08' -Case 'Hiragana モードでは素の打鍵がアプリに出ない' -Pass ($hiraMode -and $notLeaked) -Expected 'Box 空' -Actual ("stderr=$hiraMode box='" + $script:Box.Text + "'")
Reset-State

Send-VkTap -Vk 0x20 -Modifiers @(0x11)   # Ctrl+Space → Direct
Pump-Ms 300
Reset-Editor
Send-Text 'eisu'
$directOk = Wait-Condition -Condition { $script:Box.Text -ceq 'eisu' } -TimeoutMs 2000
Add-Check -Id 'T-08' -Case 'Ctrl+Space で Direct になり、打鍵がそのまま出る' -Pass $directOk -Expected 'eisu' -Actual $script:Box.Text

Send-VkTap -Vk 0x20 -Modifiers @(0x11)   # Ctrl+Space → Hiragana
Pump-Ms 300
Send-Text 'nihongo'
Send-VkTap -Vk 0x0D
$mixedOk = Wait-Condition -Condition { $script:Box.Text -ceq 'eisu日本語' } -TimeoutMs 3000
Add-Check -Id 'T-08' -Case 'Hiragana に戻して変換確定（和英混在で欠け・混入なし）' -Pass $mixedOk -Expected 'eisu日本語' -Actual $script:Box.Text

# 未確定ありで切替（切替時に未確定を確定してから Direct）
Reset-State
Send-Text 'ka'
[void](Wait-StderrLiteral -Text '[Tsuzuri:あ]' -TimeoutMs 2000)
Send-VkTap -Vk 0x20 -Modifiers @(0x11)   # 構成中に Ctrl+Space
$toggleCommit = Wait-Condition -Condition { $script:Box.Text -ceq 'か' } -TimeoutMs 2000
Add-Check -Id 'T-08' -Case '構成中に Direct へ切り替えると未確定「か」が確定する' -Pass $toggleCommit -Expected 'か' -Actual $script:Box.Text
Send-Text 'abc'
$afterToggle = Wait-Condition -Condition { $script:Box.Text -ceq 'かabc' } -TimeoutMs 2000
Add-Check -Id 'T-08' -Case '切替直後から Direct の打鍵がそのまま出る' -Pass $afterToggle -Expected 'かabc' -Actual $script:Box.Text
Send-VkTap -Vk 0x20 -Modifiers @(0x11)   # Hiragana に戻す
Pump-Ms 300
Send-Text 'nihongo'
Send-VkTap -Vk 0x0D
$mixed2 = Wait-Condition -Condition { $script:Box.Text -ceq 'かabc日本語' } -TimeoutMs 3000
Add-Check -Id 'T-08' -Case '戻して再度変換（混在状態の続きに確定）' -Pass $mixed2 -Expected 'かabc日本語' -Actual $script:Box.Text

# ---------------------------------------------------------------------------
# ---------------------------------------------------------------------------
# T-13 JIS キーボード配列（ToUnicodeEx 追従）の記号入力
# ---------------------------------------------------------------------------
# ランナーの 00000411 は既定で KBDJPN.DLL（US 配列と同じ VK マップ）を指す。
# JIS 106/109 配列を試験するため、Layout File を KBD106.DLL に切り替えてから
# LoadKeyboardLayout('00000411') する（終了時に元へ戻す）。

$klPath = 'HKLM:\SYSTEM\CurrentControlSet\Control\Keyboard Layouts\00000411'
$origLayoutFile = ''
try { $origLayoutFile = (Get-ItemProperty -LiteralPath $klPath -ErrorAction Stop).'Layout File' } catch { }
$kbd106Path = Join-Path $env:WINDIR 'System32\KBD106.DLL'
$jisAvailable = Test-Path -LiteralPath $kbd106Path
Write-Host ("[T-13] LayoutFile=$origLayoutFile kbd106=" + $jisAvailable)
$switchedLayout = $false
if ($jisAvailable -and ($origLayoutFile -notmatch 'KBD106')) {
    try {
        Set-ItemProperty -LiteralPath $klPath -Name 'Layout File' -Value 'KBD106.DLL'
        $switchedLayout = $true
    } catch { Write-Host ("[T-13] layout switch err: " + $_) }
}
$origHkl = [AccNative]::GetKeyboardLayout(0)
$hklUs = [IntPtr]::Zero
$hklJis = [IntPtr]::Zero
try {
    $hklUs = [AccNative]::LoadKeyboardLayoutW('00000409', 0x00000001)
    $hklJis = [AccNative]::LoadKeyboardLayoutW('00000411', 0x00000001)
    $jisLoaded = ($hklJis -ne [IntPtr]::Zero) -and ($hklUs -ne [IntPtr]::Zero)
    Write-Host ("[T-13] origHkl=0x{0:X} hklUs=0x{1:X} hklJis=0x{2:X}" -f $origHkl.ToInt64(), $hklUs.ToInt64(), $hklJis.ToInt64())
    if (-not $jisAvailable) {
        Add-Case -Id 'T-13' -Case 'JIS 配列の記号入力' -Status 'SKIP' -Detail 'KBD106.DLL がランナーに無い（00000411 は KBDJPN.DLL のため JIS 配列を読み込めない）'
    }
    elseif (-not $jisLoaded) {
        Add-Case -Id 'T-13' -Case 'JIS 配列の記号入力' -Status 'SKIP' -Detail 'LoadKeyboardLayout(00000409/00000411) が失敗'
    }
    else {
        # US 配列の記号ベースライン（@ と _）
        [void][AccNative]::ActivateKeyboardLayout($hklUs, 0)
        $usActive = ([AccNative]::GetKeyboardLayout(0) -eq $hklUs)
        Reset-State
        Send-VkTap -Vk 0x32 -Modifiers @(0x10)   # Shift+2 → @ (US)
        Send-VkTap -Vk 0xBD -Modifiers @(0x10)   # Shift+OEM_MINUS → _ (US)
        Send-VkTap -Vk 0x0D -Modifiers @(0x10)   # Shift+Enter → ひらがな確定
        $usSym = Wait-Condition -Condition { $script:Box.Text -ceq '@_' } -TimeoutMs 2000
        Add-Check -Id 'T-13' -Case 'US 配列: Shift+2 → @ / Shift+OEM_MINUS → _ がそのまま確定する' -Pass ($usActive -and $usSym) -Expected '@_' -Actual ("usActive=$usActive text=[" + $script:Box.Text + "]")

        # JIS 配列（KBD106.DLL）に切り替え
        [void][AccNative]::ActivateKeyboardLayout($hklJis, 0)
        $jisActive = ([AccNative]::GetKeyboardLayout(0) -eq $hklJis)
        Reset-State
        Send-VkTap -Vk 0xE2 -Modifiers @(0x10)   # Shift+OEM_102 → _
        Send-VkTap -Vk 0xC0                      # OEM_3 → @
        Send-VkTap -Vk 0xDB                      # OEM_4 → [
        Send-VkTap -Vk 0xDD                      # OEM_6 → ]
        Send-VkTap -Vk 0xBA                      # OEM_1 → :
        Send-VkTap -Vk 0xBB                      # OEM_PLUS → ;
        Send-VkTap -Vk 0xBD                      # OEM_MINUS → -
        Send-VkTap -Vk 0xDE                      # OEM_7 → ^
        Send-VkTap -Vk 0xDC                      # OEM_5 → \
        Send-VkTap -Vk 0x0D -Modifiers @(0x10)   # Shift+Enter → ひらがな確定
        $jisSymOk = Wait-Condition -Condition { $script:Box.Text -ceq '_@「」:;ー^\' } -TimeoutMs 2500
        Add-Check -Id 'T-13' -Case 'JIS 配列: _ @ [ ] : ; - ^ \ のキー入力が _@「」:;ー^\ と崩れずに確定する' -Pass ($jisActive -and $jisSymOk) -Expected '_@「」:;ー^\' -Actual ("jisActive=$jisActive text=[" + $script:Box.Text + "]")

        # JIS 配列でもローマ字入力は通常どおり変換できる
        Reset-State
        Send-Text 'nihongo'
        Send-VkTap -Vk 0x0D
        $jisRomaji = Wait-Condition -Condition { $script:Box.Text -ceq '日本語' } -TimeoutMs 3000
        Add-Check -Id 'T-13' -Case 'JIS 配列: nihongo + Enter → 日本語（ローマ字入力はそのまま）' -Pass $jisRomaji -Expected '日本語' -Actual ("text=[" + $script:Box.Text + "]")

        # 元の配列に戻す
        [void][AccNative]::ActivateKeyboardLayout($origHkl, 0)
        $restoredHkl = ([AccNative]::GetKeyboardLayout(0) -eq $origHkl)
        Add-Check -Id 'T-13' -Case 'テスト後に元のキーボード配列へ戻る' -Pass $restoredHkl -Expected ("HKL=0x{0:X}" -f $origHkl.ToInt64()) -Actual ("HKL=0x{0:X}" -f [AccNative]::GetKeyboardLayout(0).ToInt64())
    }
}
finally {
    if ($switchedLayout) {
        try { if ($hklJis -ne [IntPtr]::Zero) { [void][AccNative]::UnloadKeyboardLayout($hklJis) } } catch { }
        try { Set-ItemProperty -LiteralPath $klPath -Name 'Layout File' -Value $origLayoutFile } catch { Write-Host ("[T-13] layout restore err: " + $_) }
        Write-Host ("[T-13] LayoutFile restored=" + (Get-ItemProperty -LiteralPath $klPath).'Layout File')
    }
}

# ---------------------------------------------------------------------------
# T-19 英単語候補・F10 即時英字確定（e589903）
# ---------------------------------------------------------------------------
# T-19-01: google + Space → 1:google / 2:Google（日本語候補も残る）→ Enter で google
Reset-State
Send-Text 'google'
Send-VkTap -Vk 0x20
$enCand = Wait-StderrMatch -Pattern '1:google 2:Google 3:' -TimeoutMs 3000
$enChunk = Get-StderrChunk
Add-Check -Id 'T-19-01' -Case '英単語候補: google + Space で 1:google・2:Google が先頭に出て、日本語候補も残る' `
    -Pass $enCand -Expected '1:google 2:Google 3:...' -Actual $enChunk
Send-VkTap -Vk 0x0D
$enCommit = Wait-Condition -Condition { $script:Box.Text -ceq 'google' } -TimeoutMs 2000
Add-Check -Id 'T-19-01' -Case '英単語候補: google + Space + Enter で google を確定' -Pass $enCommit -Expected 'google' -Actual $script:Box.Text

# T-19-02: google + Space + Tab → Google を選択 → Enter で Google
Reset-State
Send-Text 'google'
Send-VkTap -Vk 0x20
[void](Wait-StderrMatch -Pattern '1:google 2:Google' -TimeoutMs 3000)
Send-VkTap -Vk 0x09   # Tab
$enTab = Wait-StderrMatch -Pattern '1:google \[2:Google\]' -TimeoutMs 2000
Add-Check -Id 'T-19-02' -Case '英単語候補: google + Space + Tab で 2:Google を選択' -Pass $enTab -Expected '1:google [2:Google]' -Actual (Get-StderrChunk)
Send-VkTap -Vk 0x0D
$enTabCommit = Wait-Condition -Condition { $script:Box.Text -ceq 'Google' } -TimeoutMs 2000
Add-Check -Id 'T-19-02' -Case '英単語候補: Tab で選んだ Google を Enter で確定' -Pass $enTabCommit -Expected 'Google' -Actual $script:Box.Text

# T-19-03: google + Enter 直接確定 → google
Reset-State
Send-Text 'google'
Send-VkTap -Vk 0x0D
$enDirect = Wait-Condition -Condition { $script:Box.Text -ceq 'google' } -TimeoutMs 2000
Add-Check -Id 'T-19-03' -Case '英単語候補: google + Enter の直接確定で google' -Pass $enDirect -Expected 'google' -Actual $script:Box.Text

# T-19-04: google 確定 + nihongo 確定 → google日本語（混在）
Reset-State
Send-Text 'google'; Send-VkTap -Vk 0x0D
[void](Wait-Condition -Condition { $script:Box.Text -ceq 'google' } -TimeoutMs 2000)
Send-Text 'nihongo'; Send-VkTap -Vk 0x0D
$enMixed = Wait-Condition -Condition { $script:Box.Text -ceq 'google日本語' } -TimeoutMs 2500
Add-Check -Id 'T-19-04' -Case '英単語+日本語の混在: google 確定に続けて nihongo + Enter → google日本語' -Pass $enMixed -Expected 'google日本語' -Actual $script:Box.Text

# T-19-05: 辞書にない fogrex + F10 → fogrex
Reset-State
Send-Text 'fogrex'
Send-VkTap -Vk 0x79   # F10
$f10Unknown = Wait-Condition -Condition { $script:Box.Text -ceq 'fogrex' } -TimeoutMs 2000
Add-Check -Id 'T-19-05' -Case 'F10 即時英字確定: 辞書にない fogrex + F10 → fogrex' -Pass $f10Unknown -Expected 'fogrex' -Actual $script:Box.Text

# T-19-06: nihongo + F10 → nihongo（日本語ローマ字でも生 ASCII を即時確定）
Reset-State
Send-Text 'nihongo'
Send-VkTap -Vk 0x79
$f10Romaji = Wait-Condition -Condition { $script:Box.Text -ceq 'nihongo' } -TimeoutMs 2000
Add-Check -Id 'T-19-06' -Case 'F10 即時英字確定: nihongo + F10 → nihongo（変換せず生 ASCII）' -Pass $f10Romaji -Expected 'nihongo' -Actual $script:Box.Text

# T-19-07: nihongo + Space（変換中）+ F10 → nihongo
Reset-State
Send-Text 'nihongo'
Send-VkTap -Vk 0x20
[void](Wait-StderrLiteral -Text '1:日本語 2:にほんご 3:ニホンゴ')
Send-VkTap -Vk 0x79
$f10Converting = Wait-Condition -Condition { $script:Box.Text -ceq 'nihongo' } -TimeoutMs 2000
Add-Check -Id 'T-19-07' -Case 'F10 即時英字確定: 変換中（nihongo + Space）に F10 → nihongo' -Pass $f10Converting -Expected 'nihongo' -Actual $script:Box.Text

# T-19-08: 未入力時の F10 は素通し（状態を壊さず、次の変換が通常どおり）
Reset-State
Send-VkTap -Vk 0x79
Pump-Ms 200
$f10Empty = ($script:Box.Text -eq '')
Send-Text 'nihongo'
Send-VkTap -Vk 0x0D
$f10ThenConvert = Wait-Condition -Condition { $script:Box.Text -ceq '日本語' } -TimeoutMs 2500
Add-Check -Id 'T-19-08' -Case '未入力時の F10 は素通しし、続く nihongo + Enter は通常どおり日本語' -Pass ($f10Empty -and $f10ThenConvert) -Expected 'F10 後=空 / 最終=日本語' -Actual ("afterF10=[" + $script:Box.Text + "] finalOk=$f10ThenConvert")

# T-01 続き: 二重起動しない / 終了で素に戻る
# ---------------------------------------------------------------------------

$arg2 = "--test-accept-injected --test-trace-log `"$(Join-Path $script:OutDir 'tsuzuri-trace2.jsonl')`""
$trace2 = Join-Path $script:OutDir 'tsuzuri-trace2.jsonl'
Remove-Item -LiteralPath $trace2 -ErrorAction SilentlyContinue
$err2 = Join-Path $script:OutDir 'tsuzuri-stderr2.log'
$out2 = Join-Path $script:OutDir 'tsuzuri-stdout2.log'
$p2 = Start-Process -FilePath $script:Exe -ArgumentList $arg2 -RedirectStandardOutput $out2 -RedirectStandardError $err2 -PassThru -WindowStyle Hidden
Start-Sleep -Milliseconds 1500
Pump-Ms 200
$secondExited = $p2.HasExited
Add-Check -Id 'T-01' -Case '二重起動しない（2 つ目は終了する）' -Pass $secondExited -Expected '終了する' -Actual ("HasExited=" + $secondExited + " pid=" + $p2.Id)
$aliveNow = -not $script:Ime.HasExited
Add-Case -Id 'T-01' -Case '常駐（試験終了時点でもプロセス生存）' -Status $(if ($aliveNow) { 'PASS' } else { 'FAIL' }) -Expected 'running' -Actual ("HasExited=" + $script:Ime.HasExited)

# 止める（2 つ目が生きていれば両方）
Stop-Tsuzuri -Process $script:Ime
if (-not $p2.HasExited) { Stop-Process -Id $p2.Id -Force -ErrorAction SilentlyContinue }
Start-Sleep -Milliseconds 600
Pump-Ms 300

# 終了後は素通しになる（フックが外れている）
Reset-Editor
Send-Text 'abc'
$restored = Wait-Condition -Condition { $script:Box.Text -ceq 'abc' } -TimeoutMs 2000
Add-Check -Id 'T-01' -Case '終了で入力が素の状態に戻る（abc がそのまま出る）' -Pass $restored -Expected 'abc' -Actual $script:Box.Text

# ---------------------------------------------------------------------------
# 集計・出力
# ---------------------------------------------------------------------------

$failCount = 0
$skipCount = 0
foreach ($r in $script:Results) {
    if ($r.Status -eq 'FAIL') { $failCount++ }
    elseif ($r.Status -eq 'SKIP') { $skipCount++ }
}
$passCount = $script:Results.Count - $failCount - $skipCount

Write-Host ''
Write-Host ("結果: {0} 件中 PASS {1} / FAIL {2} / SKIP {3}" -f $script:Results.Count, $passCount, $failCount, $skipCount)

$csvPath = Join-Path $script:OutDir 'results.csv'
$jsonPath = Join-Path $script:OutDir 'results.json'
$reportPath = Join-Path $script:OutDir 'report.md'
$script:Results | Export-Csv -LiteralPath $csvPath -NoTypeInformation -Encoding UTF8

$meta = [pscustomobject]@{
    Timestamp = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
    ExePath   = $script:Exe
    Env       = [pscustomobject]@{
        ComputerName  = $env:COMPUTERNAME
        UserName      = $env:USERNAME
        PSVersion     = $PSVersionTable.PSVersion.ToString()
        LearningOff   = $env:TSUZURI_LEARNING_ENABLED
        GitHubSha     = $env:GITHUB_SHA
    }
    Summary   = [pscustomobject]@{ Total = $script:Results.Count; Pass = $passCount; Fail = $failCount; Skip = $skipCount }
    Results   = $script:Results.ToArray()
}
$meta | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $jsonPath -Encoding UTF8

$md = @()
$md += '# Tsuzuri 受入テスト結果（自動実行）'
$md += ''
$md += "- 実行日時: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
$md += "- 実行環境: $($env:COMPUTERNAME) / user=$($env:USERNAME) / PowerShell $($PSVersionTable.PSVersion)"
$md += "- 実行ファイル: $($script:Exe)"
$md += "- commit: $($env:GITHUB_SHA)"
$md += "- 学習辞書: 無効（TSUZURI_LEARNING_ENABLED=false）"
$md += "- 合計: $($script:Results.Count) / PASS $passCount / FAIL $failCount / SKIP $skipCount"
$md += ''
$md += '| 状態 | ID | ケース | 期待 | 実際 | 詳細 |'
$md += '|---|---|---|---|---|---|'
foreach ($r in $script:Results) {
    $act = ([string]$r.Actual) -replace '\|', '\\|' -replace "`r?`n", ' '
    $exp = ([string]$r.Expected) -replace '\|', '\\|' -replace "`r?`n", ' '
    $md += ("| {0} | {1} | {2} | {3} | {4} | {5} |" -f $r.Status, $r.Id, $r.Case, $exp, $act, $r.Detail)
}
$md | Set-Content -LiteralPath $reportPath -Encoding UTF8

Write-Host ("レポート: " + $reportPath)
try { $script:Form.Close() } catch { }
if ($failCount -gt 0) { exit 1 } else { exit 0 }
