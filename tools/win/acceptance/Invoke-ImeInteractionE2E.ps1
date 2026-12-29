#Requires -Version 5.1
<#
.SYNOPSIS
  Tsuzuri の IME 競合・二重入力・Backspace・フォーカス移動 E2E（T-14〜T-17）。

.DESCRIPTION
  1. T-14 IME 競合:
     - tsuzuri-win（低レベルフック）が動作中に MS-IME をアクティブにしてメモ帳で入力 →
       Tsuzuri は素通しし、MS-IME の変換だけが動く（二重入力なし・Tsuzuri 候補ポップアップなし・
       trace の consumed=false）。
     - tsuzuri-win と Tsuzuri TSF TIP が両方有効な状態で入力 → Tsuzuri TIP だけが動き、
       二重入力・二重変換がない（trace consumed=false）。
     - TSF TIP のみ / MS-IME のみでも確認。
  2. T-15 Backspace:
     - 変換中（候補表示中）の Backspace: 読みから 1 文字消えてひらがな入力に戻る
       （nihongo + Space + Backspace + Shift+Enter → にほん）。
     - 確定後の Backspace: アプリ側で 1 文字消える（日本語 → 日本）。フックは横取りしない。
     - 低レベルフック経路と TSF 経路の両方。
  3. T-16 フォーカス変更: 入力欄 A で未確定のまま B へフォーカス移動 → B に A の文が入らない。
  4. T-17 前のフォームの文章が二重に入らない: A で nihongo+Enter → 日本語、B へ移って
     nihongo+Enter → B は 日本語 のみ（前の文が混入・反復しない）。

  PowerShell 5.1（powershell.exe -STA -File）想定、対話デスクトップ。
  結果: OutDir\results.json / results.csv / report.md / diagnostics.txt
#>
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [Parameter(Mandatory = $true)][string]$TsfDllPath,
    [string]$OutDir = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }

if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot 'results-ime-interaction' }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$script:OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$script:Exe = (Resolve-Path -LiteralPath $ExePath).Path
$script:TsfDll = (Resolve-Path -LiteralPath $TsfDllPath).Path
$script:CLSID = '{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}'
$script:PROFILE_GUID = '{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}'
$script:TsuzuriTip = "0411:$($script:CLSID)$($script:PROFILE_GUID)"

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$cs = @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public class T14Native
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

    public static string[] VisibleWindows()
    {
        var list = new List<string>();
        EnumWindows(delegate(IntPtr h, IntPtr l) {
            if (!IsWindowVisible(h)) return true;
            list.Add(ClassOf(h) + "|" + TitleOf(h));
            return true;
        }, IntPtr.Zero);
        return list.ToArray();
    }

    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint dwFlags, uint dx, uint dy, uint dwData, UIntPtr dwExtraInfo);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT rect);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int X, int Y, int W, int H, bool repaint);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }

    public static void ClickAt(int x, int y)
    {
        SetCursorPos(x, y);
        System.Threading.Thread.Sleep(60);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(50);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
    }
    [DllImport("user32.dll")] public static extern IntPtr GetKeyboardLayout(uint tid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr LoadKeyboardLayoutW(string klid, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr ActivateKeyboardLayout(IntPtr hkl, uint flags);
    [DllImport("imm32.dll")] public static extern IntPtr ImmGetContext(IntPtr hWnd);
    [DllImport("imm32.dll")] public static extern bool ImmReleaseContext(IntPtr hWnd, IntPtr hIMC);
    [DllImport("imm32.dll")] public static extern bool ImmSetOpenStatus(IntPtr hIMC, bool fOpen);
    [DllImport("imm32.dll")] public static extern bool ImmGetOpenStatus(IntPtr hIMC);
    [DllImport("imm32.dll")] public static extern bool ImmSetConversionStatus(IntPtr hIMC, int fdwConversion, int fdwSentence);
    [DllImport("imm32.dll")] public static extern bool ImmGetConversionStatus(IntPtr hIMC, out int fdwConversion, out int fdwSentence);

    public static long HklOfWindow(IntPtr h)
    {
        uint pid;
        uint tid = GetWindowThreadProcessId(h, out pid);
        return GetKeyboardLayout(tid).ToInt64();
    }
    public static IntPtr GetEditHwnd(IntPtr parent)
    {
        IntPtr found = IntPtr.Zero;
        EnumChildWindows(parent, delegate(IntPtr h, IntPtr l) {
            string c = ClassOf(h);
            if (c.IndexOf("Edit", StringComparison.OrdinalIgnoreCase) >= 0 || c.IndexOf("Rich", StringComparison.OrdinalIgnoreCase) >= 0) {
                found = h; return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static string[] EditTexts(IntPtr parent)
    {
        var list = new List<string>();
        EnumChildWindows(parent, delegate(IntPtr h, IntPtr l) {
            string c = ClassOf(h);
            if (c.IndexOf("Edit", StringComparison.OrdinalIgnoreCase) >= 0 || c.IndexOf("Rich", StringComparison.OrdinalIgnoreCase) >= 0) {
                var sb = new StringBuilder(16384);
                SendMessageText(h, sb);
                list.Add(sb.ToString());
            }
            return true;
        }, IntPtr.Zero);
        return list.ToArray();
    }
    private static void SendMessageText(IntPtr h, StringBuilder sb)
    {
        SendMessage(h, 0x000D, (IntPtr)16384, sb);
    }
    public static string GetEditText(IntPtr parent)
    {
        var arr = EditTexts(parent);
        return arr.Length > 0 ? arr[0] : "";
    }
}
'@
if (-not ('T14Native' -as [type])) { Add-Type -TypeDefinition $cs -Language CSharp }
$script:InputSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][T14Native+INPUT])

$script:Diag = New-Object System.Collections.Generic.List[string]
$script:Results = New-Object System.Collections.Generic.List[object]
$script:Procs = New-Object System.Collections.Generic.List[object]

function Diag { param([string]$Msg) $script:Diag.Add($Msg); Write-Host ("[diag] " + $Msg) }
function Add-Case {
    param([string]$Id, [string]$Case, [string]$Status, [string]$Expected = '', [string]$Actual = '', [string]$Detail = '')
    $script:Results.Add([pscustomobject]@{ Timestamp = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'); Id = $Id; Case = $Case; Status = $Status; Expected = $Expected; Actual = $Actual; Detail = $Detail })
    $color = 'Gray'; if ($Status -eq 'PASS') { $color = 'Green' } elseif ($Status -eq 'FAIL') { $color = 'Red' }
    Write-Host ("[{0}] {1} {2}" -f $Status, $Id, $Case) -ForegroundColor $color
    if ($Status -ne 'PASS') { Write-Host ("       expected='{0}' actual='{1}' {2}" -f $Expected, $Actual, $Detail) }
}
function Add-Check {
    param([string]$Id, [string]$Case, [bool]$Pass, [string]$Expected = '', [string]$Actual = '', [string]$Detail = '')
    $s = 'FAIL'; if ($Pass) { $s = 'PASS' }
    Add-Case -Id $Id -Case $Case -Status $s -Expected $Expected -Actual $Actual -Detail $Detail
}
function Pump {
    param([int]$Ms = 30)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $Ms) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 1 }
}
function Send-Raw {
    param([int]$Vk, [switch]$Up)
    $arr = New-Object 'T14Native+INPUT[]' 1
    $arr[0] = [T14Native]::Vk([uint16]$Vk, [bool]$Up)
    return [int][T14Native]::SendInput(1, $arr, $script:InputSize)
}
function Send-Tap {
    param([int]$Vk, [int[]]$Modifiers = @(), [int]$HoldMs = 30)
    foreach ($m in $Modifiers) { [void](Send-Raw -Vk $m); Pump 20 }
    [void](Send-Raw -Vk $Vk); Pump $HoldMs; [void](Send-Raw -Vk $Vk -Up)
    for ($i = $Modifiers.Count - 1; $i -ge 0; $i--) { [void](Send-Raw -Vk $Modifiers[$i] -Up); Pump 15 }
    Pump 25
}
function Send-Text {
    param([string]$Text)
    foreach ($ch in $Text.ToCharArray()) {
        $scan = [int][T14Native]::VkKeyScan($ch)
        if ($scan -lt 0) { continue }
        $vk = $scan -band 0xFF
        if ((($scan -shr 8) -band 1) -eq 1) { Send-Tap -Vk $vk -Modifiers @(0x10) } else { Send-Tap -Vk $vk }
    }
}
function Focus-Window {
    param([IntPtr]$Hwnd)
    for ($i = 1; $i -le 4; $i++) {
        [void][T14Native]::ShowWindow($Hwnd, 5); [void][T14Native]::SetForegroundWindow($Hwnd); Pump 120
        if ([T14Native]::GetForegroundWindow() -eq $Hwnd) { return $true }
        [void](Send-Raw -Vk 0x12); Pump 20; [void](Send-Raw -Vk 0x12 -Up); Pump 60
    }
    return $false
}
function Wait-Condition {
    param([scriptblock]$Condition, [int]$TimeoutMs = 5000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $TimeoutMs) { Pump 25; if (& $Condition) { return $true } }
    return [bool](& $Condition)
}
function Read-Shared {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return '' }
    try {
        $fs = [System.IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite')
        try { $sr = New-Object System.IO.StreamReader($fs, [System.Text.Encoding]::UTF8); return $sr.ReadToEnd() } finally { $fs.Dispose() }
    } catch { return '' }
}
function Strip-Ansi { param([string]$T) if ($null -eq $T) { return '' }; return ($T -replace '\x1b\[[0-9;]*[A-Za-z]', '') }
function Save-Shot {
    param([string]$Name)
    try {
        $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bmp = New-Object System.Drawing.Bitmap($b.Width, $b.Height)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
        $bmp.Save((Join-Path $script:OutDir $Name), [System.Drawing.Imaging.ImageFormat]::Png)
        $g.Dispose(); $bmp.Dispose()
    } catch { Diag ("screenshot failed: " + $_) }
}
function Get-TraceKeys {
    param([string]$TracePath)
    $keys = @()
    foreach ($line in ((Read-Shared -Path $TracePath) -split "`r?`n")) {
        if ($line -match '"event":"hook_key"') {
            try { $keys += ($line | ConvertFrom-Json) } catch { }
        }
    }
    return $keys
}
function Get-TipList {
    $list = Get-WinUserLanguageList
    foreach ($l in $list) { if ($l.LanguageTag -like 'ja*') { return $l.InputMethodTips } }
    return @()
}
function Set-JaLanguageProfile {
    param([string]$Tip)
    $new = New-WinUserLanguageList ja-JP
    $new[0].InputMethodTips.Clear()
    $new[0].InputMethodTips.Add($Tip)
    Set-WinUserLanguageList -LanguageList $new -Force
    Set-WinDefaultInputMethodOverride -InputTip $Tip
    # 新しいウィンドウが切り替え後の TIP を継承するまで少し待つ（直後だと前の TIP を拾うことがある）
    Start-Sleep -Milliseconds 600
}
function Wait-NotepadWindow {
    param($Proc, [int]$TimeoutSec = 12)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($Proc.MainWindowHandle -eq [IntPtr]::Zero -and $sw.Elapsed.TotalSeconds -lt $TimeoutSec) { $Proc.Refresh(); Pump 150 }
    return $Proc.MainWindowHandle
}
function New-Notepad {
    $p = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\notepad.exe') -PassThru
    $h = Wait-NotepadWindow -Proc $p
    return [pscustomobject]@{ Proc = $p; Hwnd = $h }
}
function Close-Notepad {
    param($Np)
    try { if ($Np -and $Np.Proc -and -not $Np.Proc.HasExited) { Stop-Process -Id $Np.Proc.Id -Force -ErrorAction SilentlyContinue } } catch { }
}
function Clear-Notepad {
    param($Np)
    [void](Focus-Window -Hwnd $Np.Hwnd); Pump 200
    Send-Tap -Vk 0x41 -Modifiers @(0x11); Pump 100
    Send-Tap -Vk 0x2E; Pump 150
}
function Click-Control {
    param($Control)
    $pt = $Control.PointToScreen((New-Object System.Drawing.Point([int]($Control.Width / 2), [int]($Control.Height / 2))))
    [T14Native]::ClickAt($pt.X, $pt.Y)
}
function Click-NotepadEdit {
    param($Np, [int]$OffsetX = 80, [int]$OffsetY = 80)
    $edit = [T14Native]::GetEditHwnd($Np.Hwnd)
    if ($edit -eq [IntPtr]::Zero) { $edit = $Np.Hwnd }
    $rc = New-Object T14Native+RECT
    [void][T14Native]::GetWindowRect($edit, [ref]$rc)
    $x = $rc.Left + $OffsetX; $y = $rc.Top + $OffsetY
    Diag ("mouse click notepad edit rect=($($rc.Left),$($rc.Top))-($($rc.Right),$($rc.Bottom)) click=($x,$y)")
    [T14Native]::ClickAt($x, $y)
}
function Move-Window {
    param([IntPtr]$Hwnd, [int]$X, [int]$Y, [int]$W, [int]$H)
    [void][T14Native]::MoveWindow($Hwnd, $X, $Y, $W, $H, $true)
}
function Has-TsuzuriPopup {
    $wins = [T14Native]::VisibleWindows()
    foreach ($w in $wins) { if ($w -match 'TsuzuriTsfCandidatePopup') { return $true } }
    return $false
}
function Enable-MsImeHiragana {
    # MS-IME は en-US システムロケールのランナーでは英数モードで起動することがある。
    # 編集コントロールが TSF 専用で ImmGetContext が NULL を返すため、IMM API ではなく
    # 変換キー (VK_CONVERT 0x1C) を送って MS-IME をひらがな入力モードに切り替える。
    param($Np)
    $edit = [T14Native]::GetEditHwnd($Np.Hwnd)
    $hkl = [T14Native]::HklOfWindow($Np.Hwnd)
    # モード切替（A→あ）が IMM の open/conversion mode に反映されるまで待つ。
    # 待ちが短いと、切替前の数キーをフックが処理してしまう（c8d54d6 以降の実態ベース判定）。
    Send-Tap -Vk 0x1C; Pump 1000
    Diag ("MS-IME: sent VK_CONVERT; edit=0x{0:X} hkl=0x{1:X}" -f $edit.ToInt64(), $hkl)
    return $true
}

# ---------------------------------------------------------------------------
# 環境
# ---------------------------------------------------------------------------
Diag ("time=" + (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'))
$idn = [Security.Principal.WindowsIdentity]::GetCurrent()
Diag ("user=" + $idn.Name + " ps=" + $PSVersionTable.PSVersion + " session=" + (Get-Process -Id $PID).SessionId + " interactive=" + [Environment]::UserInteractive)
Diag ("exe=" + $script:Exe + " tsf=" + $script:TsfDll + " commit=" + $env:GITHUB_SHA)

$env:TSUZURI_LEARNING_ENABLED = 'false'
foreach ($n in @('TSUZURI_ENDPOINT', 'TSUZURI_MODEL', 'TSUZURI_PROMPT_FORMAT', 'TSUZURI_ENTER_BEHAVIOR', 'TSUZURI_CONFIG',
        'TSUZURI_TEST_ACCEPT_INJECTED', 'TSUZURI_TEST_TRACE', 'TSUZURI_TEST_TRACE_LOG')) {
    Remove-Item -Path ("Env:" + $n) -ErrorAction SilentlyContinue
}

$existing = @(Get-Process -Name 'tsuzuri-win', 'llama-server' -ErrorAction SilentlyContinue)
if ($existing.Count -gt 0) { Diag ("既存の tsuzuri-win/llama-server が稼働中: " + (($existing | ForEach-Object { $_.ProcessName + ':' + $_.Id }) -join ', ')); Write-Host 'T-14 ABORT: existing tsuzuri-win process (exit 2)'; exit 2 }

$script:OrigLangList = $null
try { $script:OrigLangList = Get-WinUserLanguageList } catch { }
$script:OrigDefaultTip = ''
try { $script:OrigDefaultTip = [string](Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\CTF\Process\Emoji') 2>$null } catch { }
$msList = New-WinUserLanguageList ja-JP
$msTip = [string]$msList[0].InputMethodTips[0]
Diag ("ms-ime tip=" + $msTip + " tsuzuri tip=" + $script:TsuzuriTip)

$script:Ime = $null
$script:EditorForm = $null
$script:BoxA = $null
$script:BoxB = $null
$script:TracePath = Join-Path $script:OutDir 'tsuzuri-trace.jsonl'
$script:OutLog = Join-Path $script:OutDir 'tsuzuri-stdout.log'
$script:ErrLog = Join-Path $script:OutDir 'tsuzuri-stderr.log'

try {
    # TSF DLL 登録
    $reg = Join-Path $env:WINDIR 'System32\regsvr32.exe'
    $rp = Start-Process -FilePath $reg -ArgumentList @('/s', ('"' + $script:TsfDll + '"')) -Wait -PassThru
    $regOk = ($rp.ExitCode -eq 0)
    Diag ("regsvr32 exit=" + $rp.ExitCode)

    # tsuzuri-win 起動（フック）
    Remove-Item -LiteralPath $script:TracePath, $script:OutLog, $script:ErrLog -ErrorAction SilentlyContinue
    $script:Ime = Start-Process -FilePath $script:Exe -ArgumentList ('--test-accept-injected --test-trace-log "' + $script:TracePath + '"') `
        -RedirectStandardOutput $script:OutLog -RedirectStandardError $script:ErrLog -PassThru -WindowStyle Hidden
    $hookActive = $false
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt 15000) {
        if ($script:Ime.HasExited) { break }
        if ((Strip-Ansi (Read-Shared -Path $script:OutLog)) -match 'low-level hook active') { $hookActive = $true; break }
        Start-Sleep -Milliseconds 200
    }
    Diag ("tsuzuri-win pid=" + $script:Ime.Id + " hookActive=$hookActive")
    Add-Check -Id 'T-14-00' -Case '前提: TSF DLL 登録と tsuzuri-win（低レベルフック）の起動' -Pass ($regOk -and $hookActive) -Expected 'regsvr32 exit 0 / low-level hook active' -Actual ("regOk=$regOk hookActive=$hookActive")

    # =========================================================================
    # T-14: IME 競合（MS-IME / Tsuzuri TSF TIP / 両方有効）
    # =========================================================================

    # T-14-01: フック動作中 + MS-IME アクティブ → MS-IME だけが動く
    Set-JaLanguageProfile -Tip $msTip
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        [void](Enable-MsImeHiragana -Np $np); Pump 200
        $keysBefore = @(Get-TraceKeys -TracePath $script:TracePath).Count
        Send-Text 'nihongo'; Pump 300
        $popupBefore = Has-TsuzuriPopup
        Send-Tap -Vk 0x20; Pump 500
        $popupDuring = Has-TsuzuriPopup
        Send-Tap -Vk 0x0D
        # MS-IME の確定テキストは TSF 経由で少し遅れて反映されることがあるため、出るまで最大 3 秒待つ
        $txt = ''
        $swT14 = [System.Diagnostics.Stopwatch]::StartNew()
        while ($swT14.ElapsedMilliseconds -lt 3000) {
            Pump 100
            $txt = [T14Native]::GetEditText($np.Hwnd)
            if ($txt -match '日本語') { break }
        }
        Save-Shot -Name 't14-msime-hook.png'
        $keys = @(Get-TraceKeys -TracePath $script:TracePath) | Select-Object -Skip $keysBefore
        $consumed = @($keys | Where-Object { $_.consumed -eq $true }).Count
        $total = @($keys).Count
        $diagKey = $keys | Where-Object { $_.PSObject.Properties['ime_conflict'] } | Select-Object -Last 1
        $conflict = if ($diagKey) { [string]$diagKey.ime_conflict } else { '' }
        $d = if ($diagKey) { $diagKey.ime_diag } else { $null }
        $diagConverting = if ($d) { [string]$d.imm_ime_converting } else { '' }
        $diagOpen = if ($d) { [string]$d.imm_ime_open } else { '' }
        $diagLang = if ($d) { [string]$d.fg_lang_id } else { '' }
        Add-Check -Id 'T-14-01' -Case 'フック動作中 + MS-IME アクティブ（あモード・メモ帳）: nihongo+Space+Enter で MS-IME の変換だけが動き、Tsuzuri は素通し（二重入力・Tsuzuri 候補なし）' `
            -Pass (($txt -match '日本語') -and ($txt -notmatch '日本語日本語') -and (-not $popupDuring) -and ($total -gt 0) -and ($consumed -eq 0) -and ($conflict -eq 'pass_through_external_ime') -and ($diagConverting -eq 'True')) `
            -Expected 'edit に 日本語（1 回のみ）、Tsuzuri 候補なし、consumed=true が 0、ime_conflict=pass_through_external_ime、imm_ime_converting=true' `
            -Actual ("edit=[" + $txt + "] popupDuring=$popupDuring traceKeys=$total consumedTrue=$consumed conflict=[$conflict] imm_open=$diagOpen imm_converting=$diagConverting fg_lang_id=$diagLang")
    } catch { Add-Case -Id 'T-14-01' -Case 'MS-IME 競合（フック）' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }

    # T-14-02: フック + Tsuzuri TSF TIP 両方有効 → TIP だけが動き二重にならない
    Set-JaLanguageProfile -Tip $script:TsuzuriTip
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        $keysBefore = @(Get-TraceKeys -TracePath $script:TracePath).Count
        Send-Text 'nihongo'; Pump 300
        Send-Tap -Vk 0x0D; Pump 800
        $txt = [T14Native]::GetEditText($np.Hwnd)
        $keys = @(Get-TraceKeys -TracePath $script:TracePath) | Select-Object -Skip $keysBefore
        $consumed = @($keys | Where-Object { $_.consumed -eq $true }).Count
        $total = @($keys).Count
        $diagKey = $keys | Where-Object { $_.PSObject.Properties['ime_conflict'] } | Select-Object -Last 1
        $conflict = if ($diagKey) { [string]$diagKey.ime_conflict } else { '' }
        $d = if ($diagKey) { $diagKey.ime_diag } else { $null }
        $diagShm = if ($d) { [string]$d.tsuzuri_tsf_shm_active } else { '' }
        Add-Check -Id 'T-14-02' -Case 'フックと Tsuzuri TSF TIP が両方有効（メモ帳）: nihongo+Enter で 日本語 が 1 回だけ確定し、二重入力・二重変換がない（フックは素通し）' `
            -Pass (($txt -ceq '日本語') -and ($consumed -eq 0) -and ($conflict -eq 'pass_through_tsuzuri_tsf') -and ($diagShm -eq 'True')) `
            -Expected 'edit=[日本語]（1 回のみ）、consumed=true が 0、ime_conflict=pass_through_tsuzuri_tsf、tsuzuri_tsf_shm_active=true' `
            -Actual ("edit=[" + $txt + "] traceKeys=$total consumedTrue=$consumed conflict=[$conflict] tsfShm=$diagShm")
    } catch { Add-Case -Id 'T-14-02' -Case 'フック+TSF TIP 競合' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }

    # T-14-05: 日本語環境 (0x0411) で MS-IME 半角英数 (A) モード → フックが処理する（誤素通ししない）
    Set-JaLanguageProfile -Tip $msTip
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        Send-Tap -Vk 0x1D; Pump 300    # VK_NONCONVERT: MS-IME を半角英数 (A) モードへ
        $keysBefore = @(Get-TraceKeys -TracePath $script:TracePath).Count
        Send-Text 'nihongo'; Pump 300
        Send-Tap -Vk 0x0D; Pump 800
        $txt = [T14Native]::GetEditText($np.Hwnd)
        Save-Shot -Name 't14-msime-a-mode-hook.png'
        $keys = @(Get-TraceKeys -TracePath $script:TracePath) | Select-Object -Skip $keysBefore
        $consumedNew = @($keys | Where-Object { $_.consumed -eq $true }).Count
        $diagKey = $keys | Where-Object { $_.PSObject.Properties['ime_conflict'] } | Select-Object -Last 1
        $conflict = if ($diagKey) { [string]$diagKey.ime_conflict } else { '' }
        $d = if ($diagKey) { $diagKey.ime_diag } else { $null }
        $diagOpen = if ($d) { [string]$d.imm_ime_open } else { '' }
        $diagConv = if ($d) { [string]$d.imm_conv_mode } else { '' }
        $diagConverting = if ($d) { [string]$d.imm_ime_converting } else { '' }
        $diagLang = if ($d) { [string]$d.fg_lang_id } else { '' }
        $diagHkl = if ($d) { [string]$d.fg_hkl } else { '' }
        $diagOverride = if ($d) { [string]$d.input_method_override } else { '' }
        Diag ("T-14-05 A-mode: edit=[" + $txt + "] newKeys=" + @($keys).Count + " consumed=" + $consumedNew + " conflict=[" + $conflict + "] imm_open=" + $diagOpen + " imm_conv_mode=" + $diagConv + " imm_converting=" + $diagConverting + " fg_lang_id=" + $diagLang + " fg_hkl=" + $diagHkl + " override=[" + $diagOverride + "]")
        Add-Check -Id 'T-14-05' -Case '日本語環境 (0x0411) で MS-IME 半角英数 (A) モード: フックが処理して nihongo+Enter → 日本語（誤素通ししない）' `
            -Pass (($txt -ceq '日本語') -and ($consumedNew -ge 8) -and ($conflict -eq 'process_in_hook') -and ($diagConverting -eq 'False') -and ($diagLang -eq '0x0411')) `
            -Expected 'edit=[日本語]、consumed=true、ime_conflict=process_in_hook、imm_ime_converting=false、fg_lang_id=0x0411' `
            -Actual ("edit=[" + $txt + "] consumedNew=$consumedNew conflict=[$conflict] imm_open=$diagOpen imm_conv_mode=$diagConv imm_converting=$diagConverting fg_lang_id=$diagLang fg_hkl=$diagHkl override=[$diagOverride]")
    } catch { Add-Case -Id 'T-14-05' -Case 'MS-IME 半角英数 (A) モード（フック）' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }

    # フックを止めて TSF 単独に
    if ($script:Ime -and -not $script:Ime.HasExited) { Stop-Process -Id $script:Ime.Id -Force -ErrorAction SilentlyContinue }
    $script:Ime = $null
    Start-Sleep -Milliseconds 400

    # T-14-03: TSF TIP のみ（MS-IME なし）→ Tsuzuri だけが動く
    Set-JaLanguageProfile -Tip $script:TsuzuriTip
    Start-Sleep -Milliseconds 300
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        Send-Text 'nihongo'; Pump 300
        Send-Tap -Vk 0x0D; Pump 800
        $txt = [T14Native]::GetEditText($np.Hwnd)
        Add-Check -Id 'T-14-03' -Case 'Tsuzuri TSF TIP のみ（メモ帳）: nihongo+Enter → 日本語（二重入力なし）' `
            -Pass ($txt -ceq '日本語') -Expected '日本語' -Actual ("edit=[" + $txt + "]")
    } catch { Add-Case -Id 'T-14-03' -Case 'TSF TIP のみ' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }

    # T-14-04: MS-IME のみ（TSF TIP なし）→ MS-IME の変換だけ
    Set-JaLanguageProfile -Tip $msTip
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        [void](Enable-MsImeHiragana -Np $np); Pump 200
        Send-Text 'nihongo'; Pump 300
        Send-Tap -Vk 0x20; Pump 500
        $popupDuring = Has-TsuzuriPopup
        Send-Tap -Vk 0x0D; Pump 700
        $txt = [T14Native]::GetEditText($np.Hwnd)
        Add-Check -Id 'T-14-04' -Case 'MS-IME のみ（メモ帳）: nihongo+Space+Enter で MS-IME の変換だけが動き、Tsuzuri 候補ポップアップは出ない' `
            -Pass (($txt -match '日本語') -and (-not $popupDuring)) `
            -Expected 'edit に 日本語、Tsuzuri 候補なし' -Actual ("edit=[" + $txt + "] popupDuring=$popupDuring")
    } catch { Add-Case -Id 'T-14-04' -Case 'MS-IME のみ' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }

    # TSF 経路は Tsuzuri TIP をアクティブにしてから（子プロセスのメモ帳が TIP を継承する）
    Set-JaLanguageProfile -Tip $script:TsuzuriTip
    Start-Sleep -Milliseconds 300

    # =========================================================================
    # TSF 経路の Backspace / フォーカス / 二重入力（2 つのメモ帳）
    # =========================================================================
    # T-15-03: TSF 変換中の Backspace
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        Send-Text 'nihongo'; Pump 300
        Send-Tap -Vk 0x20; Pump 300
        Send-Tap -Vk 0x08; Pump 300
        Send-Tap -Vk 0x0D -Modifiers @(0x10); Pump 800
        $txt = [T14Native]::GetEditText($np.Hwnd)
        Add-Check -Id 'T-15-03' -Case 'TSF: 変換中の Backspace で読みから 1 文字消え、ひらがな入力に戻る（nihongo+Space+Backspace+Shift+Enter → にほん）' `
            -Pass ($txt -ceq 'にほん') -Expected 'にほん' -Actual ("edit=[" + $txt + "]")
    } catch { Add-Case -Id 'T-15-03' -Case 'TSF: 変換中 Backspace' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }

    # T-15-04: TSF 確定後の Backspace
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 700
        $before = [T14Native]::GetEditText($np.Hwnd)
        Send-Tap -Vk 0x08; Pump 400
        $after = [T14Native]::GetEditText($np.Hwnd)
        Add-Check -Id 'T-15-04' -Case 'TSF: 確定後の Backspace はアプリ側で 1 文字消える（日本語 → 日本）' `
            -Pass (($before -ceq '日本語') -and ($after -ceq '日本')) `
            -Expected 'before=日本語 / after=日本' -Actual ("before=[" + $before + "] after=[" + $after + "]")
    } catch { Add-Case -Id 'T-15-04' -Case 'TSF: 確定後 Backspace' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }

    # T-16-02: TSF フォーカス変更（A 未確定 → B へ）
    $npA = New-Notepad; $npB = New-Notepad
    try {
        [void](Focus-Window -Hwnd $npA.Hwnd); Pump 300
        Send-Text 'ashita'; Pump 300           # A で未確定（あした と表示）
        [void](Focus-Window -Hwnd $npB.Hwnd); Pump 300
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $bTxt = [T14Native]::GetEditText($npB.Hwnd)
        $aTxt = [T14Native]::GetEditText($npA.Hwnd)
        Add-Check -Id 'T-16-02' -Case 'TSF: A で未確定のまま B のメモ帳へフォーカス移動 → B に A の文が入らず、B では変換が継続できる（A: ashita 未確定 → B: nihongo+Enter → 日本語）' `
            -Pass (($bTxt -ceq '日本語') -and ($bTxt -notmatch 'あした')) `
            -Expected 'B=日本語（A の あした が混入しない）' -Actual ("A=[" + $aTxt + "] B=[" + $bTxt + "]")
    } catch { Add-Case -Id 'T-16-02' -Case 'TSF: フォーカス変更' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $npA; Close-Notepad -Np $npB; Pump 300 }

    # T-17-02: TSF 前のフォームの文章が二重に入らない
    $npA = New-Notepad; $npB = New-Notepad
    try {
        [void](Focus-Window -Hwnd $npA.Hwnd); Pump 300
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $aTxt = [T14Native]::GetEditText($npA.Hwnd)
        [void](Focus-Window -Hwnd $npB.Hwnd); Pump 300
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $bTxt = [T14Native]::GetEditText($npB.Hwnd)
        Add-Check -Id 'T-17-02' -Case 'TSF: A で nihongo+Enter（日本語）→ B で nihongo+Enter → B は 日本語 のみ（前の文の混入・反復なし）' `
            -Pass (($aTxt -ceq '日本語') -and ($bTxt -ceq '日本語')) `
            -Expected 'A=日本語 / B=日本語（反復なし）' -Actual ("A=[" + $aTxt + "] B=[" + $bTxt + "]")
    } catch { Add-Case -Id 'T-17-02' -Case 'TSF: 前のフォームの二重入力' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $npA; Close-Notepad -Np $npB; Pump 300 }

    # T-16-08: TSF マウスクリックで別のメモ帳へ（A 確定後）
    $npA = New-Notepad; $npB = New-Notepad
    try {
        Move-Window -Hwnd $npA.Hwnd -X 0 -Y 0 -W 500 -H 700
        Move-Window -Hwnd $npB.Hwnd -X 510 -Y 0 -W 500 -H 700
        Pump 250
        [void](Focus-Window -Hwnd $npA.Hwnd); Pump 300
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $aTxt = [T14Native]::GetEditText($npA.Hwnd)
        Click-NotepadEdit -Np $npB; Pump 500
        $fgB = ([T14Native]::GetForegroundWindow() -eq $npB.Hwnd)
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $bTxt = [T14Native]::GetEditText($npB.Hwnd)
        Add-Check -Id 'T-16-08' -Case 'TSF: マウスクリックで A→B のメモ帳へ移動（A 確定後）→ B に A が混ざらない（B: nihongo+Enter → 日本語）' `
            -Pass (($aTxt -ceq '日本語') -and $fgB -and ($bTxt -ceq '日本語')) `
            -Expected 'A=日本語 / B=日本語 / クリックで B が前景' -Actual ("A=[" + $aTxt + "] B=[" + $bTxt + "] fgB=$fgB")
    } catch { Add-Case -Id 'T-16-08' -Case 'TSF: マウスクリック移動（確定後）' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $npA; Close-Notepad -Np $npB; Pump 300 }

    # T-16-09: TSF マウスクリックで別のメモ帳へ（A 未確定）
    $npA = New-Notepad; $npB = New-Notepad
    try {
        Move-Window -Hwnd $npA.Hwnd -X 0 -Y 0 -W 500 -H 700
        Move-Window -Hwnd $npB.Hwnd -X 510 -Y 0 -W 500 -H 700
        Pump 250
        [void](Focus-Window -Hwnd $npA.Hwnd); Pump 300
        Send-Text 'ashita'; Pump 300
        Click-NotepadEdit -Np $npB; Pump 500
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $bTxt = [T14Native]::GetEditText($npB.Hwnd)
        $aTxt = [T14Native]::GetEditText($npA.Hwnd)
        Add-Check -Id 'T-16-09' -Case 'TSF: 構成中（あした）にマウスクリックで B のメモ帳へ移動 → B に A が混ざらない（B: nihongo+Enter → 日本語）' `
            -Pass (($bTxt -ceq '日本語') -and ($bTxt -notmatch 'あした')) `
            -Expected 'B=日本語（A の あした が混入しない）' -Actual ("A=[" + $aTxt + "] B=[" + $bTxt + "]")
    } catch { Add-Case -Id 'T-16-09' -Case 'TSF: マウスクリック移動（構成中）' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $npA; Close-Notepad -Np $npB; Pump 300 }

    # T-16-10: TSF 構成中に Left
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        Send-Text 'ashita'; Pump 300
        $beforeKey = [T14Native]::GetEditText($np.Hwnd)
        Send-Tap -Vk 0x25; Pump 300
        $afterKey = [T14Native]::GetEditText($np.Hwnd)
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $txt = [T14Native]::GetEditText($np.Hwnd)
        Add-Check -Id 'T-16-10' -Case 'TSF: 構成中（あした）に Left → 未確定を破棄して素通し、その後 nihongo+Enter → 日本語のみ' `
            -Pass (($afterKey -eq '') -and ($txt -ceq '日本語')) `
            -Expected 'Left 直後=空 / 最終=日本語' -Actual ("before=[" + $beforeKey + "] afterLeft=[" + $afterKey + "] final=[" + $txt + "]")
    } catch { Add-Case -Id 'T-16-10' -Case 'TSF: 構成中 Left' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }

    # T-16-11: TSF 構成中に Delete
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        Send-Text 'ashita'; Pump 300
        $beforeKey = [T14Native]::GetEditText($np.Hwnd)
        Send-Tap -Vk 0x2E; Pump 300
        $afterKey = [T14Native]::GetEditText($np.Hwnd)
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $txt = [T14Native]::GetEditText($np.Hwnd)
        Add-Check -Id 'T-16-11' -Case 'TSF: 構成中（あした）に Delete → 未確定を破棄して素通し、その後 nihongo+Enter → 日本語のみ' `
            -Pass (($afterKey -eq '') -and ($txt -ceq '日本語')) `
            -Expected 'Delete 直後=空 / 最終=日本語' -Actual ("before=[" + $beforeKey + "] afterDelete=[" + $afterKey + "] final=[" + $txt + "]")
    } catch { Add-Case -Id 'T-16-11' -Case 'TSF: 構成中 Delete' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }

    # T-16-12: TSF 構成中に Ctrl+A
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        Send-Text 'ashita'; Pump 300
        $beforeKey = [T14Native]::GetEditText($np.Hwnd)
        Send-Tap -Vk 0x41 -Modifiers @(0x11); Pump 300
        $afterKey = [T14Native]::GetEditText($np.Hwnd)
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $txt = [T14Native]::GetEditText($np.Hwnd)
        Add-Check -Id 'T-16-12' -Case 'TSF: 構成中（あした）に Ctrl+A → 未確定を破棄して素通し、その後 nihongo+Enter → 日本語のみ' `
            -Pass (($afterKey -eq '') -and ($txt -ceq '日本語')) `
            -Expected 'Ctrl+A 直後=空 / 最終=日本語' -Actual ("before=[" + $beforeKey + "] afterCtrlA=[" + $afterKey + "] final=[" + $txt + "]")
    } catch { Add-Case -Id 'T-16-12' -Case 'TSF: 構成中 Ctrl+A' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }

    # T-17-04: TSF 外部削除（Ctrl+A + Delete）
    $np = New-Notepad
    try {
        Clear-Notepad -Np $np
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $before = [T14Native]::GetEditText($np.Hwnd)
        Send-Tap -Vk 0x41 -Modifiers @(0x11); Pump 120
        Send-Tap -Vk 0x2E; Pump 200
        $cleared = [T14Native]::GetEditText($np.Hwnd)
        Send-Text 'nihongo'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
        $after = [T14Native]::GetEditText($np.Hwnd)
        Add-Check -Id 'T-17-04' -Case 'TSF: 外部削除（Ctrl+A+Delete）後に入力 → 日本語のみ（A の文が混ざらない）' `
            -Pass (($before -ceq '日本語') -and ($cleared -eq '') -and ($after -ceq '日本語')) `
            -Expected 'before=日本語 / 削除後=空 / 再入力後=日本語' -Actual ("before=[" + $before + "] cleared=[" + $cleared + "] after=[" + $after + "]")
    } catch { Add-Case -Id 'T-17-04' -Case 'TSF: 外部削除' -Status 'FAIL' -Detail ($_.Exception.Message) } finally { Close-Notepad -Np $np; Pump 300 }
    # =========================================================================
    # T-15 / T-16 / T-17: 低レベルフック（2 欄エディタ）
    # =========================================================================
    Set-JaLanguageProfile -Tip $script:TsuzuriTip
    # 2 欄の WinForms エディタ
    $form = New-Object System.Windows.Forms.Form
    $form.Text = 'Tsuzuri IME Interaction Editor (T-14..17)'
    $form.Width = 900; $form.Height = 320; $form.StartPosition = 'CenterScreen'; $form.TopMost = $true
    $a = New-Object System.Windows.Forms.TextBox
    $a.Multiline = $true; $a.AcceptsReturn = $false; $a.AcceptsTab = $false; $a.ScrollBars = 'Vertical'
    $a.SetBounds(10, 10, 860, 130); $a.TabIndex = 0
    $b = New-Object System.Windows.Forms.TextBox
    $b.Multiline = $true; $b.AcceptsReturn = $false; $b.AcceptsTab = $false; $b.ScrollBars = 'Vertical'
    $b.SetBounds(10, 150, 860, 130); $b.TabIndex = 1
    [void]$form.Controls.Add($a); [void]$form.Controls.Add($b)
    # WinForms TextBox は Ctrl+A の SelectAll を標準で処理しないため、テスト用エディタとして実装する
    # （フックが Ctrl+A を素通しした場合にのみ KeyDown が届き、全選択される）。
    $selectAllHandler = { param($s, $e) if ($e.Control -and ($e.KeyCode -eq [System.Windows.Forms.Keys]::A)) { $s.SelectAll(); $e.SuppressKeyPress = $true } }
    $a.Add_KeyDown($selectAllHandler); $b.Add_KeyDown($selectAllHandler)
    $form.Show(); $form.Activate(); [void]$a.Focus(); Pump 300
    $script:EditorForm = $form; $script:BoxA = $a; $script:BoxB = $b

    # このフェーズは低レベルフック経路の検証。フォームはこの PowerShell スレッド上にあり、
    # ja-JP のままだと Tsuzuri TSF TIP が入力を受けてしまうため、en-US 配列に切り替えて
    # フックがキーを処理する状態にする（TSF は別プロセスのメモ帳で検証）。
    $editorOrigHkl = [T14Native]::GetKeyboardLayout(0)
    $editorHklUs = [T14Native]::LoadKeyboardLayoutW('00000409', 0x00000001)
    [void][T14Native]::ActivateKeyboardLayout($editorHklUs, 0)
    Diag ("editor hkl orig=0x{0:X} now=0x{1:X}" -f $editorOrigHkl.ToInt64(), [T14Native]::GetKeyboardLayout(0).ToInt64())

    # T-14 フェーズの trace を保存（フック再起動で上書きされるため）
    try { Copy-Item -LiteralPath $script:TracePath -Destination (Join-Path $script:OutDir 'tsuzuri-trace-t14.jsonl') -Force } catch { }
    # フックを再起動
    Remove-Item -LiteralPath $script:TracePath, $script:OutLog, $script:ErrLog -ErrorAction SilentlyContinue
    $script:Ime = Start-Process -FilePath $script:Exe -ArgumentList ('--test-accept-injected --test-trace-log "' + $script:TracePath + '"') `
        -RedirectStandardOutput $script:OutLog -RedirectStandardError $script:ErrLog -PassThru -WindowStyle Hidden
    $hookActive = $false
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt 15000) {
        if ($script:Ime.HasExited) { break }
        if ((Strip-Ansi (Read-Shared -Path $script:OutLog)) -match 'low-level hook active') { $hookActive = $true; break }
        Start-Sleep -Milliseconds 200
    }
    Diag ("tsuzuri-win (editor phase) hookActive=$hookActive")

    # T-15-01: 変換中の Backspace → 読みから 1 文字消えてひらがなに戻る
    try {
        $a.Clear(); $b.Clear(); [void](Focus-Window -Hwnd $form.Handle); [void]$a.Focus(); Pump 100
        Send-Text 'nihongo'; Pump 250
        Send-Tap -Vk 0x20; Pump 300          # Space → 変換中
        Send-Tap -Vk 0x08; Pump 300          # Backspace → 1 文字消えて Composing
        Send-Tap -Vk 0x0D -Modifiers @(0x10) # Shift+Enter → ひらがな確定
        $ok = Wait-Condition -Condition { $a.Text -ceq 'にほん' } -TimeoutMs 2500
        Add-Check -Id 'T-15-01' -Case 'フック: 変換中（候補表示中）の Backspace で読みから 1 文字消え、ひらがな入力に戻る（nihongo+Space+Backspace+Shift+Enter → にほん）' `
            -Pass $ok -Expected 'にほん' -Actual ("A=[" + $a.Text + "]")
    } catch { Add-Case -Id 'T-15-01' -Case 'フック: 変換中 Backspace' -Status 'FAIL' -Detail ($_.Exception.Message) }

    # T-15-02: 確定後の Backspace → アプリ側で 1 文字消える（横取りしない）
    try {
        $a.Clear(); [void]$a.Focus(); Pump 100
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $before = $a.Text
        $keysBefore = @(Get-TraceKeys -TracePath $script:TracePath).Count
        Send-Tap -Vk 0x08; Pump 400
        $after = $a.Text
        $keysAfter = @(Get-TraceKeys -TracePath $script:TracePath)
        $bs = $keysAfter | Where-Object { $_.vk -eq 8 } | Select-Object -Last 1
        $consumedBs = if ($bs) { [bool]$bs.consumed } else { $true }
        Add-Check -Id 'T-15-02' -Case 'フック: 確定後の Backspace はアプリ側で 1 文字消える（日本語 → 日本）— Tsuzuri が横取りしない（trace consumed=false）' `
            -Pass (($before -ceq '日本語') -and ($after -ceq '日本') -and ($bs -and -not $consumedBs)) `
            -Expected 'before=日本語 / after=日本 / Backspace の consumed=false' `
            -Actual ("before=[" + $before + "] after=[" + $after + "] bsConsumed=$consumedBs")
    } catch { Add-Case -Id 'T-15-02' -Case 'フック: 確定後 Backspace' -Status 'FAIL' -Detail ($_.Exception.Message) }

    # T-16-01: フォーカス変更で前の未確定入力が混入しない（A → B）
    try {
        $a.Clear(); $b.Clear(); [void]$a.Focus(); Pump 100
        Send-Text 'ashita'; Pump 250       # A で未確定のまま（あした と表示）
        [void]$b.Focus(); Pump 250         # B へフォーカス移動
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $bTxt = $b.Text; $aTxt = $a.Text
        Add-Check -Id 'T-16-01' -Case 'フック: A で未確定のまま B へフォーカス移動 → B に A の文が入らず、B では変換が継続できる（A: ashita 未確定 → B: nihongo+Enter → 日本語）' `
            -Pass (($bTxt -ceq '日本語') -and ($bTxt -notmatch 'あした')) `
            -Expected 'B=日本語（A の あした が混入しない）' -Actual ("A=[" + $aTxt + "] B=[" + $bTxt + "]")
    } catch { Add-Case -Id 'T-16-01' -Case 'フック: フォーカス変更' -Status 'FAIL' -Detail ($_.Exception.Message) }

    # T-17-01: 前のフォームの文章が二重に入らない
    try {
        $a.Clear(); $b.Clear(); [void]$a.Focus(); Pump 100
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $aTxt = $a.Text
        [void]$b.Focus(); Pump 250
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $bTxt = $b.Text
        Add-Check -Id 'T-17-01' -Case 'フック: A で nihongo+Enter（日本語）→ B で nihongo+Enter → B は 日本語 のみ（前の文の混入・反復なし）' `
            -Pass (($aTxt -ceq '日本語') -and ($bTxt -ceq '日本語')) `
            -Expected 'A=日本語 / B=日本語（反復なし）' -Actual ("A=[" + $aTxt + "] B=[" + $bTxt + "]")
    } catch { Add-Case -Id 'T-17-01' -Case 'フック: 前のフォームの二重入力' -Status 'FAIL' -Detail ($_.Exception.Message) }

    # T-16-03: フック: マウスクリックで別の入力欄へ（A 確定後）
    try {
        $a.Clear(); $b.Clear(); [void](Focus-Window -Hwnd $form.Handle); [void]$a.Focus(); Pump 100
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $aTxt = $a.Text
        Click-Control -Control $b; Pump 300
        $bFocused = $b.Focused
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $bTxt = $b.Text
        Add-Check -Id 'T-16-03' -Case 'フック: マウスクリックで A→B の入力欄へ移動（A 確定後）→ B に A が混ざらない（B: nihongo+Enter → 日本語）' `
            -Pass (($aTxt -ceq '日本語') -and $bFocused -and ($bTxt -ceq '日本語')) `
            -Expected 'A=日本語 / B=日本語 / クリックで B にフォーカス' -Actual ("A=[" + $aTxt + "] B=[" + $bTxt + "] bFocused=$bFocused")
    } catch { Add-Case -Id 'T-16-03' -Case 'フック: マウスクリック移動' -Status 'FAIL' -Detail ($_.Exception.Message) }

    # T-16-04: フック: 構成中に同じ入力欄をマウスクリック
    try {
        $a.Clear(); $b.Clear(); [void](Focus-Window -Hwnd $form.Handle); [void]$a.Focus(); Pump 100
        Send-Text 'ashita'; Pump 250        # 未確定（フックは内部状態のみ保持し、インライン表示しない）
        $pt = $a.PointToScreen((New-Object System.Drawing.Point(40, 30)))
        [T14Native]::ClickAt($pt.X, $pt.Y); Pump 300
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $aTxt = $a.Text
        Add-Check -Id 'T-16-04' -Case 'フック: 構成中（ashita）に同じ入力欄をマウスクリック → 未確定を破棄して素通し、その後 nihongo+Enter → 日本語のみ' `
            -Pass ($aTxt -ceq '日本語') -Expected 'A=日本語（あしたが混ざらない）' -Actual ("A=[" + $aTxt + "]")
    } catch { Add-Case -Id 'T-16-04' -Case 'フック: 構成中マウスクリック' -Status 'FAIL' -Detail ($_.Exception.Message) }

    # T-16-05: フック: 構成中に Left → 未確定を破棄して素通し
    try {
        $a.Clear(); $b.Clear(); [void]$a.Focus(); Pump 100
        Send-Text 'ashita'; Pump 250
        Send-Tap -Vk 0x25; Pump 250
        $keys = @(Get-TraceKeys -TracePath $script:TracePath)
        $left = $keys | Where-Object { $_.vk -eq 0x25 } | Select-Object -Last 1
        $leftPass = if ($left) { -not [bool]$left.consumed } else { $false }
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $aTxt = $a.Text
        Add-Check -Id 'T-16-05' -Case 'フック: 構成中（ashita）に Left → 未確定を破棄して素通し（trace consumed=false）、その後 nihongo+Enter → 日本語のみ' `
            -Pass (($aTxt -ceq '日本語') -and $leftPass) `
            -Expected 'A=日本語 / Left の consumed=false' -Actual ("A=[" + $aTxt + "] leftPass=$leftPass")
    } catch { Add-Case -Id 'T-16-05' -Case 'フック: 構成中 Left' -Status 'FAIL' -Detail ($_.Exception.Message) }

    # T-16-06: フック: 構成中に Delete → 未確定を破棄して素通し
    try {
        $a.Clear(); $b.Clear(); [void]$a.Focus(); Pump 100
        Send-Text 'ashita'; Pump 250
        Send-Tap -Vk 0x2E; Pump 250
        $keys = @(Get-TraceKeys -TracePath $script:TracePath)
        $del = $keys | Where-Object { $_.vk -eq 0x2E } | Select-Object -Last 1
        $delPass = if ($del) { -not [bool]$del.consumed } else { $false }
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $aTxt = $a.Text
        Add-Check -Id 'T-16-06' -Case 'フック: 構成中（ashita）に Delete → 未確定を破棄して素通し（trace consumed=false）、その後 nihongo+Enter → 日本語のみ' `
            -Pass (($aTxt -ceq '日本語') -and $delPass) `
            -Expected 'A=日本語 / Delete の consumed=false' -Actual ("A=[" + $aTxt + "] delPass=$delPass")
    } catch { Add-Case -Id 'T-16-06' -Case 'フック: 構成中 Delete' -Status 'FAIL' -Detail ($_.Exception.Message) }

    # T-16-07: フック: 構成中に Ctrl+A → 未確定を破棄して素通し
    try {
        $a.Clear(); $b.Clear(); [void]$a.Focus(); Pump 100
        Send-Text 'ashita'; Pump 250
        Send-Tap -Vk 0x41 -Modifiers @(0x11); Pump 250
        $keys = @(Get-TraceKeys -TracePath $script:TracePath)
        $ca = $keys | Where-Object { $_.vk -eq 0x41 } | Select-Object -Last 1
        $caPass = if ($ca) { -not [bool]$ca.consumed } else { $false }
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $aTxt = $a.Text
        Add-Check -Id 'T-16-07' -Case 'フック: 構成中（ashita）に Ctrl+A → 未確定を破棄して素通し（trace consumed=false）、その後 nihongo+Enter → 日本語のみ' `
            -Pass (($aTxt -ceq '日本語') -and $caPass) `
            -Expected 'A=日本語 / Ctrl+A の consumed=false' -Actual ("A=[" + $aTxt + "] ctrlAPass=$caPass")
    } catch { Add-Case -Id 'T-16-07' -Case 'フック: 構成中 Ctrl+A' -Status 'FAIL' -Detail ($_.Exception.Message) }

    # T-17-03: フック: 外部削除（Ctrl+A + Delete）
    try {
        $a.Clear(); [void]$a.Focus(); Pump 100
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $before = $a.Text
        Send-Tap -Vk 0x41 -Modifiers @(0x11) -HoldMs 80; Pump 250
        $selAfterCtrlA = $a.SelectionLength
        Send-Tap -Vk 0x2E -HoldMs 80; Pump 250
        $cleared = $a.Text
        $selAfterDelete = $a.SelectionLength
        Diag ("T-17-03 before=[" + $before + "] selAfterCtrlA=$selAfterCtrlA cleared=[" + $cleared + "] selAfterDelete=$selAfterDelete")
        Send-Text 'nihongo'; Pump 250; Send-Tap -Vk 0x0D; Pump 700
        $after = $a.Text
        Add-Check -Id 'T-17-03' -Case 'フック: 外部削除（Ctrl+A+Delete）後に入力 → 日本語のみ（A の文が混ざらない）' `
            -Pass (($before -ceq '日本語') -and ($cleared -eq '') -and ($after -ceq '日本語')) `
            -Expected 'before=日本語 / 削除後=空 / 再入力後=日本語' -Actual ("before=[" + $before + "] selAfterCtrlA=$selAfterCtrlA cleared=[" + $cleared + "] selAfterDelete=$selAfterDelete after=[" + $after + "]")
    } catch { Add-Case -Id 'T-17-03' -Case 'フック: 外部削除' -Status 'FAIL' -Detail ($_.Exception.Message) }

    try { $script:EditorForm.Close(); $script:EditorForm.Dispose() } catch { }
    $script:EditorForm = $null
    try { [void][T14Native]::ActivateKeyboardLayout($editorOrigHkl, 0) } catch { }
    if ($script:Ime -and -not $script:Ime.HasExited) { Stop-Process -Id $script:Ime.Id -Force -ErrorAction SilentlyContinue }
    $script:Ime = $null
    Start-Sleep -Milliseconds 400


} finally {
    try { if ($script:Ime -and -not $script:Ime.HasExited) { Stop-Process -Id $script:Ime.Id -Force -ErrorAction SilentlyContinue } } catch { }
    try { if ($script:EditorForm) { $script:EditorForm.Close(); $script:EditorForm.Dispose() } } catch { }
    try { Get-Process -Name 'notepad' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue } catch { }
    try { if ($script:OrigLangList) { Set-WinUserLanguageList -LanguageList $script:OrigLangList -Force } } catch { }
    try { Set-WinDefaultInputMethodOverride -InputTip '' } catch { }
    try { $null = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\regsvr32.exe') -ArgumentList @('/s', '/u', ('"' + $script:TsfDll + '"')) -Wait -PassThru } catch { }
}

# 出力
$fail = 0; $skip = 0; $pass = 0
foreach ($r in $script:Results) { if ($r.Status -eq 'FAIL') { $fail++ } elseif ($r.Status -eq 'SKIP') { $skip++ } else { $pass++ } }
$script:Results | Export-Csv -LiteralPath (Join-Path $script:OutDir 'results.csv') -NoTypeInformation -Encoding UTF8
[System.IO.File]::WriteAllLines((Join-Path $script:OutDir 'diagnostics.txt'), $script:Diag, (New-Object System.Text.UTF8Encoding($false)))
$meta = [pscustomobject]@{ Timestamp = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'); Commit = $env:GITHUB_SHA; Summary = [pscustomobject]@{ Total = $script:Results.Count; Pass = $pass; Fail = $fail; Skip = $skip }; Results = $script:Results.ToArray() }
[System.IO.File]::WriteAllText((Join-Path $script:OutDir 'results.json'), ($meta | ConvertTo-Json -Depth 6), (New-Object System.Text.UTF8Encoding($false)))
$md = @('# Tsuzuri IME 競合・Backspace・フォーカス E2E 結果（T-14〜T-17）', '', "- 実行日時: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')", "- 環境: $($env:COMPUTERNAME) / user=$($env:USERNAME) / PowerShell $($PSVersionTable.PSVersion)", "- commit: $($env:GITHUB_SHA)", "- 合計: $($script:Results.Count) / PASS $pass / FAIL $fail / SKIP $skip", '', '| 状態 | ID | ケース | 期待 | 実際 | 詳細 |', '|---|---|---|---|---|---|')
foreach ($r in $script:Results) {
    $a = ([string]$r.Actual) -replace '\|', '\|' -replace "`r?`n", ' '
    $e = ([string]$r.Expected) -replace '\|', '\|' -replace "`r?`n", ' '
    $d = ([string]$r.Detail) -replace '\|', '\|' -replace "`r?`n", ' '
    $md += ("| {0} | {1} | {2} | {3} | {4} | {5} |" -f $r.Status, $r.Id, $r.Case, $e, $a, $d)
}
[System.IO.File]::WriteAllLines((Join-Path $script:OutDir 'report.md'), $md, (New-Object System.Text.UTF8Encoding($false)))
Write-Host ''
Write-Host ("T-14..17 E2E: {0} 件中 PASS {1} / FAIL {2} / SKIP {3}" -f $script:Results.Count, $pass, $fail, $skip)
if ($fail -gt 0) { exit 1 } else { exit 0 }
