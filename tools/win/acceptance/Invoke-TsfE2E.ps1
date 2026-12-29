#Requires -Version 5.1
<#
.SYNOPSIS
  Tsuzuri TSF TIP（tsuzuri_tsf.dll）の Windows 実機 E2E テスト（T-09）。

.DESCRIPTION
  1. tsuzuri_tsf.dll を regsvr32 /s で登録し、COM/TSF の登録状態を確認する
  2. ja-JP のユーザー言語リストに Tsuzuri TIP を入れ、既定入力方法に設定する
  3. メモ帳（クラシック Notepad）と Edge でローマ字を打ち、実際の受信文字列で判定する
     - 確定（Enter）→ 日本語
     - Esc で取消（生ローマ字）
     - 候補選択（Space で変換 → Down → Enter）
     - 候補ポップアップの可視化（可視ウィンドウ/UIA で観測）
     - 学習辞書（%APPDATA%\tsuzuri\learning.json）に記録
  4. 終了時に言語リストを元に戻し、TIP 登録を解除する

  PowerShell 5.1（powershell.exe -STA -File）想定。International 系コマンドレットを直接使う。
  結果: OutDir\results.json / results.csv / report.md / tsuzuri-learning.json / *.png / diagnostics.txt
#>
param(
    [Parameter(Mandatory = $true)][string]$DllPath,
    [string]$OutDir = '',
    [switch]$SkipEdge,
    [switch]$KeepRegistered,
    [string]$CodeExePath = '',
    [switch]$SkipVscode
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }

if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot 'results-tsf' }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$script:OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$script:Dll = (Resolve-Path -LiteralPath $DllPath).Path

$DLL_NAME = Split-Path -Leaf $script:Dll
$CLSID = '{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}'
$PROFILE_GUID = '{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}'
$TIP = "0411:$CLSID$PROFILE_GUID"
$script:Diag = New-Object System.Collections.Generic.List[string]

function Diag {
    param([string]$Msg)
    $script:Diag.Add($Msg)
    Write-Host ("[diag] " + $Msg)
}

# ---------------------------------------------------------------------------
# Win32 (SendInput / ウィンドウ列挙 / エディタ文字列)
# ---------------------------------------------------------------------------

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$cs = @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public class TsfE2ENative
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
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int cmd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetKeyboardLayout(uint idThread);

    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumWindowsProc cb, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern IntPtr SendMessage(IntPtr hWnd, uint msg, IntPtr wParam, StringBuilder lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern IntPtr SendMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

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

    public static string[] VisibleWindows()
    {
        List<string> list = new List<string>();
        EnumWindows(delegate(IntPtr h, IntPtr l) {
            if (!IsWindowVisible(h)) return true;
            StringBuilder cls = new StringBuilder(256);
            GetClassName(h, cls, 256);
            StringBuilder t = new StringBuilder(256);
            GetWindowText(h, t, 256);
            uint pid; GetWindowThreadProcessId(h, out pid);
            list.Add(h.ToInt64() + "|" + pid + "|" + cls.ToString() + "|" + t.ToString());
            return true;
        }, IntPtr.Zero);
        return list.ToArray();
    }

    public static string GetEditTexts(IntPtr parent)
    {
        List<string> list = new List<string>();
        EnumChildWindows(parent, delegate(IntPtr h, IntPtr l) {
            StringBuilder cls = new StringBuilder(256);
            GetClassName(h, cls, 256);
            string c = cls.ToString();
            if (c.IndexOf("Edit", StringComparison.OrdinalIgnoreCase) >= 0 || c.IndexOf("Rich", StringComparison.OrdinalIgnoreCase) >= 0) {
                StringBuilder sb = new StringBuilder(16384);
                long n = SendMessage(h, 0x000D, (IntPtr)16384, sb).ToInt64(); // WM_GETTEXT
                list.Add(c + "=>[" + sb.ToString() + "]");
            }
            return true;
        }, IntPtr.Zero);
        return string.Join(" ;; ", list.ToArray());
    }

    public static IntPtr GetKeyboardLayoutForWindow(IntPtr hWnd)
    {
        uint pid;
        uint tid = GetWindowThreadProcessId(hWnd, out pid);
        return GetKeyboardLayout(tid);
    }

    public static string GetEditText(IntPtr parent)
    {
        // 最初の Edit/Rich コントロールの文字列だけを返す
        string all = GetEditTexts(parent);
        int i = all.IndexOf("=>[", StringComparison.Ordinal);
        if (i < 0) return "";
        string s = all.Substring(i + 3);
        if (s.EndsWith("]")) s = s.Substring(0, s.Length - 1);
        return s;
    }

    public static bool SetEditText(IntPtr parent, string text)
    {
        bool done = false;
        EnumChildWindows(parent, delegate(IntPtr h, IntPtr l) {
            StringBuilder cls = new StringBuilder(256);
            GetClassName(h, cls, 256);
            string c = cls.ToString();
            if (!done && (c.IndexOf("Edit", StringComparison.OrdinalIgnoreCase) >= 0 || c.IndexOf("Rich", StringComparison.OrdinalIgnoreCase) >= 0)) {
                IntPtr p = Marshal.StringToHGlobalUni(text);
                SendMessage(h, 0x000C, IntPtr.Zero, p); // WM_SETTEXT
                Marshal.FreeHGlobal(p);
                done = true;
            }
            return true;
        }, IntPtr.Zero);
        return done;
    }
}
'@
if (-not ('TsfE2ENative' -as [type])) { Add-Type -TypeDefinition $cs -Language CSharp }
$script:InputSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][TsfE2ENative+INPUT])

function Pump {
    param([int]$Ms = 30)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $Ms) {
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 1
    }
}

function Send-Raw {
    param([int]$Vk, [switch]$Up)
    $arr = New-Object 'TsfE2ENative+INPUT[]' 1
    $arr[0] = [TsfE2ENative]::Vk([uint16]$Vk, [bool]$Up)
    return [int][TsfE2ENative]::SendInput(1, $arr, $script:InputSize)
}

function Send-Tap {
    param([int]$Vk, [int[]]$Modifiers = @(), [int]$HoldMs = 30)
    foreach ($m in $Modifiers) { [void](Send-Raw -Vk $m); Pump 20 }
    [void](Send-Raw -Vk $Vk)
    Pump $HoldMs
    [void](Send-Raw -Vk $Vk -Up)
    for ($i = $Modifiers.Count - 1; $i -ge 0; $i--) { [void](Send-Raw -Vk $Modifiers[$i] -Up); Pump 15 }
    Pump 25
}

function Send-TextVk {
    param([string]$Text)
    foreach ($ch in $Text.ToCharArray()) {
        $scan = [int][TsfE2ENative]::VkKeyScan($ch)
        if ($scan -lt 0) { Diag ("VkKeyScan failed: " + $ch); continue }
        $vk = $scan -band 0xFF
        if ((($scan -shr 8) -band 1) -eq 1) { Send-Tap -Vk $vk -Modifiers @(0x10) } else { Send-Tap -Vk $vk }
    }
}

function Focus-Window {
    param([IntPtr]$Hwnd)
    for ($i = 0; $i -lt 4; $i++) {
        [void][TsfE2ENative]::ShowWindow($Hwnd, 5)
        [void][TsfE2ENative]::SetForegroundWindow($Hwnd)
        Pump 120
        if ([TsfE2ENative]::GetForegroundWindow() -eq $Hwnd) { return $true }
        [void](Send-Raw -Vk 0x12); Pump 20; [void](Send-Raw -Vk 0x12 -Up); Pump 60
    }
    return $false
}

function Clear-AppText {
    param([IntPtr]$Hwnd)
    Send-Tap -Vk 0x41 -Modifiers @(0x11)   # Ctrl+A
    Pump 120
    [void](Send-Raw -Vk 0x2E); Pump 40; [void](Send-Raw -Vk 0x2E -Up); Pump 150
    try { [void][TsfE2ENative]::SetEditText($Hwnd, '') } catch { }
    Pump 150
}

function Read-ClipboardAfterSelectAll {
    param([IntPtr]$Hwnd)
    [System.Windows.Forms.Clipboard]::Clear()
    Send-Tap -Vk 0x41 -Modifiers @(0x11)
    Pump 120
    Send-Tap -Vk 0x43 -Modifiers @(0x11)
    Pump 300
    try { return [System.Windows.Forms.Clipboard]::GetText() } catch { return '' }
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

function Get-UiaElements {
    param([int]$ProcessId = 0)
    $list = New-Object System.Collections.Generic.List[string]
    try {
        Add-Type -AssemblyName UIAutomationClient -ErrorAction Stop
        Add-Type -AssemblyName UIAutomationTypes -ErrorAction Stop
        $root = [System.Windows.Automation.AutomationElement]::RootElement
        $cond = [System.Windows.Automation.Condition]::TrueCondition
        if ($ProcessId -gt 0) {
            $cond = New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $ProcessId)
        }
        $all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
        foreach ($e in $all) {
            try {
                $cur = $e.Current
                $list.Add(("{0}|{1}|{2}" -f $cur.ControlType.ProgrammaticName, $cur.Name, $cur.ClassName))
            } catch { }
        }
    } catch { $list.Add("<uia error: " + $_.Exception.Message + ">") }
    return $list.ToArray()
}

# ---------------------------------------------------------------------------
# 結果
# ---------------------------------------------------------------------------

$script:Results = New-Object System.Collections.Generic.List[object]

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

# ---------------------------------------------------------------------------
# 環境・登録
# ---------------------------------------------------------------------------

Diag ("time=" + (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'))
$idn = [Security.Principal.WindowsIdentity]::GetCurrent()
$prin = New-Object Security.Principal.WindowsPrincipal($idn)
Diag ("user=" + $idn.Name + " admin=" + $prin.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) +
    " ps=" + $PSVersionTable.PSVersion + " session=" + (Get-Process -Id $PID).SessionId +
    " interactive=" + [Environment]::UserInteractive)
try { Diag ("screen=" + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width + "x" + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height) } catch { }

try {
    $ctf = Get-Process -Name ctfmon -ErrorAction SilentlyContinue
    Diag ("ctfmon=" + $(if ($ctf) { ($ctf | ForEach-Object { $_.Id }) -join ',' } else { 'none' }))
} catch { }

# テスト用に TSUZURI_* 環境変数を消す（既定の設定・学習辞書パスで動かす）
$envNames = @('TSUZURI_ENDPOINT', 'TSUZURI_MODEL', 'TSUZURI_PROMPT_FORMAT', 'TSUZURI_ENTER_BEHAVIOR',
    'TSUZURI_CONFIG', 'TSUZURI_LEARNING_PATH', 'TSUZURI_LEARNING_ENABLED',
    'TSUZURI_TEST_ACCEPT_INJECTED', 'TSUZURI_TEST_TRACE', 'TSUZURI_TEST_TRACE_LOG')
foreach ($n in $envNames) { Remove-Item -Path ("Env:" + $n) -ErrorAction SilentlyContinue }

# JIS 106/109 配列（KBD106.DLL）を有効化する。ランナーの 00000411 は既定で
# KBDJPN.DLL（US 配列と同じ VK マップ）を指すため、Layout File を切り替えてから
# ja-JP プロファイルを設定する（終了時に元へ戻す）。
$script:KlPath = 'HKLM:\SYSTEM\CurrentControlSet\Control\Keyboard Layouts\00000411'
$script:OrigLayoutFile = ''
try { $script:OrigLayoutFile = (Get-ItemProperty -LiteralPath $script:KlPath -ErrorAction Stop).'Layout File' } catch { }
$script:JisLayoutAvailable = Test-Path -LiteralPath (Join-Path $env:WINDIR 'System32\KBD106.DLL')
$script:SwitchedLayout = $false
if ($script:JisLayoutAvailable -and ($script:OrigLayoutFile -notmatch 'KBD106')) {
    try { Set-ItemProperty -LiteralPath $script:KlPath -Name 'Layout File' -Value 'KBD106.DLL'; $script:SwitchedLayout = $true } catch { Diag ("layout switch err: " + $_) }
}
Diag ("jis_layout_available=" + $script:JisLayoutAvailable + " origLayoutFile=" + $script:OrigLayoutFile + " switched=" + $script:SwitchedLayout)

$learningDefault = Join-Path $env:APPDATA 'tsuzuri\learning.json'
if (Test-Path -LiteralPath $learningDefault) { Remove-Item -LiteralPath $learningDefault -Force -ErrorAction SilentlyContinue }

# --- TSF-01 登録 ---
$reg = Join-Path $env:WINDIR 'System32\regsvr32.exe'
$rp = Start-Process -FilePath $reg -ArgumentList @('/s', ('"' + $script:Dll + '"')) -Wait -PassThru
$regOk = ($rp.ExitCode -eq 0)
$clsKey = "HKLM:\SOFTWARE\Classes\CLSID\$CLSID\InprocServer32"
$tipKey = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$CLSID\LanguageProfile\0x00000411\$PROFILE_GUID"
$clsExists = Test-Path -LiteralPath $clsKey
$tipExists = Test-Path -LiteralPath $tipKey
$inproc = ''
if ($clsExists) { try { $inproc = (Get-ItemProperty -LiteralPath $clsKey).'(default)' } catch { } }
Add-Check -Id 'TSF-01' -Case 'regsvr32 /s で登録できる（COM CLSID + TSF LanguageProfile 0x0411）' `
    -Pass ($regOk -and $clsExists -and $tipExists -and ($inproc -ieq $script:Dll)) `
    -Expected ("exit=0, InprocServer32=$($script:Dll), CTF TIP LanguageProfile 0x00000411") `
    -Actual ("exit=$($rp.ExitCode) cls=$clsExists inproc=$inproc ctfTip=$tipExists")
Diag ("CTF TIP key=" + $tipExists)
try { Diag ("CTF TIP subkeys: " + ((Get-ChildItem -LiteralPath "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$CLSID" -Recurse -ErrorAction Stop | ForEach-Object { $_.Name }) -join ' ; ')) } catch { }

# ---------------------------------------------------------------------------
# 言語プロファイル（ja-JP に Tsuzuri TIP を設定）
# ---------------------------------------------------------------------------

$origList = $null
try {
    $origList = Get-WinUserLanguageList
    Diag ("lang before: " + (($origList | ForEach-Object { $_.LanguageTag + "=[" + ($_.InputMethodTips -join ',') + "]" }) -join ' '))
} catch { Diag ("Get-WinUserLanguageList before err: " + $_) }

$langSetOk = $false
try {
    $new = New-WinUserLanguageList ja-JP
    $new[0].InputMethodTips.Clear()
    $new[0].InputMethodTips.Add($TIP)
    Set-WinUserLanguageList -LanguageList $new -Force
    $langSetOk = $true
} catch { Diag ("Set-WinUserLanguageList err: " + $_) }
try {
    Set-WinDefaultInputMethodOverride -InputTip $TIP
} catch { Diag ("Set-WinDefaultInputMethodOverride err: " + $_) }

$langAfter = @()
$tipPresent = $false
try {
    $langAfter = Get-WinUserLanguageList
    foreach ($l in $langAfter) { if ($l.InputMethodTips -contains $TIP) { $tipPresent = $true } }
    Diag ("lang after: " + (($langAfter | ForEach-Object { $_.LanguageTag + "=[" + ($_.InputMethodTips -join ',') + "]" }) -join ' '))
} catch { Diag ("Get-WinUserLanguageList after err: " + $_) }
Add-Check -Id 'TSF-02' -Case 'ja-JP の入力プロファイルに Tsuzuri TIP を設定できる（言語リスト + 既定入力方法）' `
    -Pass ($langSetOk -and $tipPresent) -Expected ("InputMethodTips に " + $TIP) `
    -Actual ("set=$langSetOk present=$tipPresent list=" + (($langAfter | ForEach-Object { $_.LanguageTag + ":[" + ($_.InputMethodTips -join ',') + "]" }) -join ' '))

# ---------------------------------------------------------------------------
# メモ帳
# ---------------------------------------------------------------------------

$np = $null
try {
    $np = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\notepad.exe') -PassThru
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($np.MainWindowHandle -eq [IntPtr]::Zero -and $sw.Elapsed.TotalSeconds -lt 12) { $np.Refresh(); Pump 100 }
    if ($np.MainWindowHandle -eq [IntPtr]::Zero) { throw 'メモ帳のウィンドウが現れない' }
    Diag ("notepad pid=" + $np.Id + " hwnd=0x" + $np.MainWindowHandle.ToInt64().ToString('x') + " title=" + $np.MainWindowTitle)

    $fgOk = Focus-Window -Hwnd $np.MainWindowHandle
    Diag ("notepad foreground=" + $fgOk)
    Pump 400
    $loaded = Get-ModuleLoaded -ProcessName 'notepad' -ModuleName $DLL_NAME
    Add-Check -Id 'TSF-03' -Case 'メモ帳プロセスに tsuzuri_tsf.dll がロードされる（TIP が有効）' -Pass $loaded `
        -Expected ("notepad のモジュールに " + $DLL_NAME) -Actual ("loaded=" + $loaded)

    # --- TSF-04: 確定（nihongo + Enter → 日本語） ---
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'nihongo'
    Pump 400
    Diag ("TSF-04 edit after typing=[" + [TsfE2ENative]::GetEditText($np.MainWindowHandle) + "]")
    Send-Tap -Vk 0x0D
    Pump 700
    $edit4 = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    $clip4 = Read-ClipboardAfterSelectAll -Hwnd $np.MainWindowHandle
    Add-Check -Id 'TSF-04' -Case 'メモ帳: nihongo + Enter → 確定「日本語」' `
        -Pass (($edit4 -ceq '日本語') -and ($clip4.Trim() -ceq '日本語')) `
        -Expected '日本語（WM_GETTEXT / クリップボード）' -Actual ("edit=[" + $edit4 + "] clip=[" + $clip4 + "]")

    # --- TSF-20: 未確定下線（ITfDisplayAttributeProvider） ---
    $catKey = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$CLSID\Category\Category\{046B8C80-1647-40F7-9B21-B93B81AABC1B}\$CLSID"
    $catOk = Test-Path -LiteralPath $catKey
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'nihongo'
    Pump 600
    Save-Screenshot -Name 'tsf-underline-composing.png'
    Send-Tap -Vk 0x20   # Space → 変換中（実線）
    Pump 600
    Save-Screenshot -Name 'tsf-underline-converting.png'
    Send-Tap -Vk 0x1B; Pump 150; Send-Tap -Vk 0x1B; Pump 150
    Add-Check -Id 'TSF-20' -Case '未確定下線（ITfDisplayAttributeProvider）: TIP の Category に GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER が登録され、構成中（点線）・変換中（実線）のスクリーンショットを保存' `
        -Pass $catOk `
        -Expected ('Category\\Category\\{046B8C80-1647-40F7-9B21-B93B81AABC1B}\\' + $CLSID + ' 存在 + tsf-underline-composing.png / tsf-underline-converting.png') `
        -Actual ("categoryRegistered=$catOk composingShot=" + (Test-Path -LiteralPath (Join-Path $script:OutDir 'tsf-underline-composing.png')) + " convertingShot=" + (Test-Path -LiteralPath (Join-Path $script:OutDir 'tsf-underline-converting.png'))) `
        -Detail '下線の描画はスクリーンショット（tsf-underline-*.png）で目視確認する'

    # --- TSF-08 + TSF-07: Space 変換 → 候補 UI 観測 → Down → Enter → にほんご ---
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'nihongo'
    Pump 400
    $winBefore = [TsfE2ENative]::VisibleWindows()
    $uiaBefore = Get-UiaElements -ProcessId $np.Id
    Send-Tap -Vk 0x20   # Space → 変換開始
    Pump 700
    $winAfter = [TsfE2ENative]::VisibleWindows()
    $uiaAfter = Get-UiaElements -ProcessId $np.Id
    $newWin = @()
    foreach ($w in $winAfter) { if ($winBefore -notcontains $w) { $newWin += $w } }
    $newUia = @()
    foreach ($u in $uiaAfter) { if ($uiaBefore -notcontains $u) { $newUia += $u } }
    Save-Screenshot -Name 'tsf-candidates-state.png'
    Diag ("after Space new windows: [" + ($newWin -join ' ; ') + "]")
    Diag ("after Space new uia: [" + ($newUia -join ' ; ') + "]")
    Diag ("edit after Space=[" + [TsfE2ENative]::GetEditText($np.MainWindowHandle) + "]")

    $candTokens = @('日本語', 'にほんご', 'ニホンゴ')
    $newWinText = ($newWin -join "`n")
    $newUiaText = ($newUia -join "`n")
    $hasNewWindow = ($newWin.Count -gt 0)
    $candInWindow = $false
    foreach ($t in $candTokens) { if ($newWinText -match [regex]::Escape($t)) { $candInWindow = $true } }
    $candInUiaList = $false
    foreach ($u in $newUia) {
        if ($u -match 'ControlType\.(ListItem|List|MenuItem)') {
            foreach ($t in $candTokens) { if ($u -match [regex]::Escape($t)) { $candInUiaList = $true } }
        }
    }
    $popupObserved = ($hasNewWindow -or $candInUiaList)
    Add-Check -Id 'TSF-08' -Case '変換時の候補ポップアップが観測できる（可視ウィンドウ / UIA の候補リスト）' `
        -Pass $popupObserved -Expected '候補 UI（可視ウィンドウまたは UIA のリスト項目に候補）' `
        -Actual ("newWindows=$($newWin.Count) [" + $newWinText + "] newUia=$($newUia.Count) [" + $newUiaText + "]") `
        -Detail '候補 UI が無い場合は FAIL（未実装）。tsf-candidates-state.png 参照'

    Send-Tap -Vk 0x28   # Down → 2 番目 にほんご
    Pump 200
    Send-Tap -Vk 0x0D   # Enter → 選択候補を確定
    Pump 700
    $edit7 = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    $clip7 = Read-ClipboardAfterSelectAll -Hwnd $np.MainWindowHandle
    Add-Check -Id 'TSF-07' -Case 'メモ帳: Space で変換 → Down → Enter で 2 番目の候補「にほんご」を確定' `
        -Pass (($edit7 -ceq 'にほんご') -and ($clip7.Trim() -ceq 'にほんご')) `
        -Expected 'にほんご' -Actual ("edit=[" + $edit7 + "] clip=[" + $clip7 + "]")

    # --- TSF-12: 学習辞書の優先（TSF-07 で にほんご を確定した後の同じ入力） ---
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'nihongo'
    Pump 400
    Send-Tap -Vk 0x0D
    Pump 700
    $edit12 = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    $clip12 = Read-ClipboardAfterSelectAll -Hwnd $np.MainWindowHandle
    Add-Check -Id 'TSF-12' -Case 'メモ帳: 学習後に nihongo + Enter を再実行 → 直前に確定した「にほんご」が優先される' `
        -Pass (($edit12 -ceq 'にほんご') -and ($clip12.Trim() -ceq 'にほんご')) `
        -Expected 'にほんご（学習辞書の優先）' -Actual ("edit=[" + $edit12 + "] clip=[" + $clip12 + "]")

    # --- TSF-05: Esc 1 回 → 生ローマ字に戻り Enter で生ローマ字確定 ---
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'nihongo'
    Pump 400
    Send-Tap -Vk 0x1B   # Esc
    Pump 400
    Diag ("TSF-05 edit after Esc=[" + [TsfE2ENative]::GetEditText($np.MainWindowHandle) + "]")
    Send-Tap -Vk 0x0D
    Pump 700
    $edit5 = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    $clip5 = Read-ClipboardAfterSelectAll -Hwnd $np.MainWindowHandle
    Add-Check -Id 'TSF-05' -Case 'メモ帳: nihongo + Esc + Enter → 取消で生ローマ字「nihongo」が確定（変換後ではない）' `
        -Pass (($edit5 -ceq 'nihongo') -and ($clip5.Trim() -ceq 'nihongo')) `
        -Expected 'nihongo' -Actual ("edit=[" + $edit5 + "] clip=[" + $clip5 + "]")

    # --- TSF-06: Esc 2 回 → 入力破棄 → 変換後も生ローマ字も出ない ---
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'nihongo'
    Pump 400
    Send-Tap -Vk 0x1B
    Pump 200
    Send-Tap -Vk 0x1B
    Pump 300
    Diag ("TSF-06 edit after Esc2=[" + [TsfE2ENative]::GetEditText($np.MainWindowHandle) + "]")
    Send-Tap -Vk 0x0D
    Pump 700
    $edit6 = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    $clip6 = Read-ClipboardAfterSelectAll -Hwnd $np.MainWindowHandle
    $noConverted6 = (($edit6 -notmatch '日本語|にほんご|ニホンゴ') -and ($edit6 -notmatch 'nihongo'))
    Add-Check -Id 'TSF-06' -Case 'メモ帳: nihongo + Esc + Esc + Enter → 入力破棄（変換後も生ローマ字も残らない）' `
        -Pass $noConverted6 -Expected '日本語/にほんご/nihongo を含まない（空・改行可）' `
        -Actual ("edit=[" + $edit6 + "] clip=[" + $clip6 + "]")

    # --- TSF-09: 学習辞書（既定パス %APPDATA%\tsuzuri\learning.json） ---
    $learningOk = $false
    $learningDetail = ''
    if (Test-Path -LiteralPath $learningDefault) {
        Copy-Item -LiteralPath $learningDefault -Destination (Join-Path $script:OutDir 'tsuzuri-learning.json') -Force
        try {
            $lj = Get-Content -LiteralPath $learningDefault -Raw -Encoding UTF8 | ConvertFrom-Json
            $entry = $null
            if ($lj.entries) { $entry = $lj.entries.nihongo }
            if ($entry) {
                foreach ($e in $entry) { if ($e.text -eq '日本語') { $learningOk = $true } }
            }
            $learningDetail = ($lj | ConvertTo-Json -Depth 5 -Compress)
        } catch { $learningDetail = ("parse err: " + $_) }
    } else { $learningDetail = 'learning.json が作られていない' }
    Add-Check -Id 'TSF-09' -Case '学習辞書（既定パス %APPDATA%\tsuzuri\learning.json）に nihongo→日本語 が記録される' `
        -Pass $learningOk -Expected 'entries.nihongo に text=日本語' -Actual $learningDetail

    # --- TSF-19: JIS 配列（ja-JP プロファイル）での記号入力 ---
    $npHkl = [TsfE2ENative]::GetKeyboardLayoutForWindow($np.MainWindowHandle)
    Diag ("notepad hkl=0x" + $npHkl.ToInt64().ToString('X'))
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-Tap -Vk 0xE2 -Modifiers @(0x10)   # Shift+OEM_102 → _
    Send-Tap -Vk 0xC0                      # OEM_3 → @
    Send-Tap -Vk 0xDB                      # OEM_4 → [
    Send-Tap -Vk 0xDD                      # OEM_6 → ]
    Send-Tap -Vk 0xBA                      # OEM_1 → :
    Send-Tap -Vk 0xBB                      # OEM_PLUS → ;
    Send-Tap -Vk 0xBD                      # OEM_MINUS → -
    Send-Tap -Vk 0xDE                      # OEM_7 → ^
    Send-Tap -Vk 0xDC                      # OEM_5 → \
    Pump 400
    Send-Tap -Vk 0x0D -Modifiers @(0x10)   # Shift+Enter → ひらがな確定
    Pump 800
    $edit19 = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    $clip19 = Read-ClipboardAfterSelectAll -Hwnd $np.MainWindowHandle
    Diag ("TSF-19 edit=[" + $edit19 + "] clip=[" + $clip19 + "]")
    if (-not $script:JisLayoutAvailable) {
        Add-Case -Id 'TSF-19' -Case 'メモ帳（ja-JP/JIS 配列）: _ @ [ ] : ; - ^ \ のキー入力が _@「」:;ー^\ と確定する' -Status 'SKIP' `
            -Detail 'KBD106.DLL がランナーに無い（00000411 は KBDJPN.DLL のため JIS 配列を読み込めない）'
    }
    else {
        Add-Check -Id 'TSF-19' -Case 'メモ帳（ja-JP/JIS 配列）: _ @ [ ] : ; - ^ \ のキー入力が _@「」:;ー^\ と確定する' `
            -Pass (($edit19 -ceq '_@「」:;ー^\') -and ($clip19.Trim() -ceq '_@「」:;ー^\')) `
            -Expected '_@「」:;ー^\' -Actual ("hkl=0x" + $npHkl.ToInt64().ToString('X') + " edit=[" + $edit19 + "] clip=[" + $clip19 + "]")
    }

    # --- TSF-21: google + Space → 候補に google / Google → Enter で google ---
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'google'
    Pump 300
    $winBeforeEn = [TsfE2ENative]::VisibleWindows()
    $uiaBeforeEn = Get-UiaElements -ProcessId $np.Id
    Send-Tap -Vk 0x20; Pump 700
    $winAfterEn = [TsfE2ENative]::VisibleWindows()
    $uiaAfterEn = Get-UiaElements -ProcessId $np.Id
    $newEnWin = @(); foreach ($w in $winAfterEn) { if ($winBeforeEn -notcontains $w) { $newEnWin += $w } }
    $newEnUia = @(); foreach ($u in $uiaAfterEn) { if ($uiaBeforeEn -notcontains $u) { $newEnUia += $u } }
    $enWinText = ($newEnWin -join ' ; '); $enUiaText = ($newEnUia -join ' ; ')
    Save-Screenshot -Name 'tsf-english-candidates.png'
    $enCandOk = ((($enWinText -match 'google') -and ($enWinText -match 'Google')) -or (($enUiaText -match 'google') -and ($enUiaText -match 'Google')))
    Send-Tap -Vk 0x0D; Pump 700
    $edit21 = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    Diag ("TSF-21 newWindows=[" + $enWinText + "] newUia=[" + $enUiaText + "] edit=[" + $edit21 + "]")
    Add-Check -Id 'TSF-21' -Case 'メモ帳: google + Space で候補に google / Google が表示され、Enter で google を確定' `
        -Pass ($enCandOk -and ($edit21 -ceq 'google')) -Expected '候補に google と Google、edit=[google]' `
        -Actual ("candOk=$enCandOk edit=[" + $edit21 + "]")

    # --- TSF-22: google + Space + Down → Google → Enter ---
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'google'; Pump 300
    Send-Tap -Vk 0x20; Pump 500
    Send-Tap -Vk 0x28; Pump 200   # Down → 2 番目 Google
    Send-Tap -Vk 0x0D; Pump 700
    $edit22 = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    Add-Check -Id 'TSF-22' -Case 'メモ帳: google + Space + Down + Enter で 2 番目の候補 Google を確定' `
        -Pass ($edit22 -ceq 'Google') -Expected 'Google' -Actual ("edit=[" + $edit22 + "]")

    # --- TSF-23: python + Enter → python、続けて tenki + Enter → 天気（混在） ---
    # TSF-22 で google を学習したため、学習の影響を受けない python を使う。
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'python'; Pump 300; Send-Tap -Vk 0x0D; Pump 700
    $edit23a = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    Send-TextVk 'tenki'; Pump 300; Send-Tap -Vk 0x0D; Pump 800
    $edit23 = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    Add-Check -Id 'TSF-23' -Case 'メモ帳: python + Enter → python に続けて tenki + Enter → 天気（混在 python天気）' `
        -Pass (($edit23a -ceq 'python') -and ($edit23 -ceq 'python天気')) -Expected 'python → python天気' `
        -Actual ("afterPython=[" + $edit23a + "] final=[" + $edit23 + "]")

    # --- TSF-24: F10 即時英字確定（辞書外 fogrex / nihongo / 変換中 nihongo） ---
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'fogrex'; Pump 300; Send-Tap -Vk 0x79; Pump 500
    $f10a = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'nihongo'; Pump 300; Send-Tap -Vk 0x79; Pump 500
    $f10b = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-TextVk 'nihongo'; Pump 300; Send-Tap -Vk 0x20; Pump 500; Send-Tap -Vk 0x79; Pump 500
    $f10c = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    Add-Check -Id 'TSF-24' -Case 'メモ帳: F10 で fogrex → fogrex、nihongo → nihongo、変換中 nihongo → nihongo（生 ASCII を即時確定）' `
        -Pass (($f10a -ceq 'fogrex') -and ($f10b -ceq 'nihongo') -and ($f10c -ceq 'nihongo')) `
        -Expected 'fogrex / nihongo / nihongo' -Actual ("fogrex=[" + $f10a + "] nihongo=[" + $f10b + "] converting=[" + $f10c + "]")

    # --- TSF-25: 未入力時の F10 は素通し ---
    Clear-AppText -Hwnd $np.MainWindowHandle
    Send-Tap -Vk 0x79; Pump 300
    $f10Empty = [TsfE2ENative]::GetEditText($np.MainWindowHandle)
    Add-Check -Id 'TSF-25' -Case 'メモ帳: 未入力時の F10 は素通し（テキストは空のまま）' `
        -Pass ($f10Empty -eq '') -Expected 'edit=[]' -Actual ("edit=[" + $f10Empty + "]")
}
catch {
    Add-Case -Id 'TSF-04..09' -Case 'メモ帳テストの途中で例外' -Status 'FAIL' -Detail ($_.Exception.Message + ' @ ' + $_.InvocationInfo.PositionMessage)
}
finally {
    try { if ($np -and -not $np.HasExited) { Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue } } catch { }
    Pump 300
}

# ---------------------------------------------------------------------------
# Edge（ブラウザ）
# ---------------------------------------------------------------------------

if ($SkipEdge) {
    Add-Case -Id 'TSF-10' -Case 'ブラウザ（Edge）: nihongo + Enter → 日本語' -Status 'SKIP' -Detail '-SkipEdge'
}
else {
    $edge = 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
    if (-not (Test-Path -LiteralPath $edge)) {
        Add-Case -Id 'TSF-10' -Case 'ブラウザ（Edge）: nihongo + Enter → 日本語' -Status 'SKIP' -Detail 'Edge が無い'
    }
    else {
        try {
            Get-Process -Name msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
            Pump 300
            $html = Join-Path $script:OutDir 'tsf-editor.html'
            $body = '<html><head><meta charset="utf-8"><title>TsuzuriTsfTest</title></head><body><textarea id="t" style="width:800px;height:300px" autofocus></textarea><script>window.onload=function(){document.getElementById("t").focus();}</script></body></html>'
            Set-Content -LiteralPath $html -Value $body -Encoding UTF8
            $url = ([System.Uri]$html).AbsoluteUri
            $profileDir = Join-Path $env:TEMP 'tsuzuri-tsf-edge-profile'
            $edgeArgs = "--new-window `"$url`" --no-first-run --no-default-browser-check --disable-sync --user-data-dir=`"$profileDir`""
            [void](Start-Process -FilePath $edge -ArgumentList $edgeArgs -PassThru)
            $edgeWin = $null
            $sw = [System.Diagnostics.Stopwatch]::StartNew()
            while ($sw.Elapsed.TotalSeconds -lt 20 -and -not $edgeWin) {
                Pump 300
                $edgeWin = Get-Process -Name 'msedge' -ErrorAction SilentlyContinue |
                    Where-Object { $_.MainWindowHandle -ne 0 -and $_.MainWindowTitle -match 'TsuzuriTsfTest' } |
                    Select-Object -First 1
            }
            if (-not $edgeWin) { throw 'Edge のウィンドウが見つからない' }
            $fg2 = Focus-Window -Hwnd $edgeWin.MainWindowHandle
            Diag ("edge pid=" + $edgeWin.Id + " fg=" + $fg2 + " title=" + $edgeWin.MainWindowTitle)
            Pump 600
            $edgeLoaded = Get-ModuleLoaded -ProcessName 'msedge' -ModuleName $DLL_NAME
            Diag ("edge loaded tsuzuri_tsf.dll=" + $edgeLoaded)
            Add-Check -Id 'TSF-13' -Case 'Edge プロセスに tsuzuri_tsf.dll がロードされる（TIP が有効）' -Pass $edgeLoaded `
                -Expected ("msedge のモジュールに " + $DLL_NAME) -Actual ("loaded=" + $edgeLoaded)
            Send-Tap -Vk 0x41 -Modifiers @(0x11); Pump 100
            [void](Send-Raw -Vk 0x2E); Pump 40; [void](Send-Raw -Vk 0x2E -Up); Pump 200
            # 学習辞書の影響を受けない語を使う（nihongo は TSF-07 で にほんご が学習され優先になるため）
            Send-TextVk 'tenki'
            Pump 400
            Send-Tap -Vk 0x0D
            Pump 800
            $clipEdge = Read-ClipboardAfterSelectAll -Hwnd $edgeWin.MainWindowHandle
            Add-Check -Id 'TSF-10' -Case 'ブラウザ（Edge）: tenki + Enter → 確定「天気」' `
                -Pass ($clipEdge.Trim() -ceq '天気') `
                -Expected '天気' -Actual ("clip=[" + $clipEdge + "]")
        }
        catch {
            Add-Case -Id 'TSF-10' -Case 'ブラウザ（Edge）: nihongo + Enter → 日本語' -Status 'SKIP' -Detail ("自動化不成立: " + $_.Exception.Message)
        }
        finally {
            Get-Process -Name msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
            Pump 300
        }
    }
}

# VSCode（ポータブル版 Code.exe を -CodeExePath で渡した場合）
$codeExe = ''
if (-not $SkipVscode -and -not [string]::IsNullOrEmpty($CodeExePath) -and (Test-Path -LiteralPath $CodeExePath)) {
    $codeExe = (Resolve-Path -LiteralPath $CodeExePath).Path
}
if (-not $codeExe) {
    $why = if ($SkipVscode) { '-SkipVscode' }
           elseif ([string]::IsNullOrEmpty($CodeExePath)) { 'runner に VSCode (code) が無い（-CodeExePath 未指定）' }
           else { "Code.exe が見つからない: $CodeExePath" }
    Add-Case -Id 'TSF-11' -Case 'VSCode: nihongo + Enter → 日本語' -Status 'SKIP' -Detail $why
    foreach ($id in @('TSF-14', 'TSF-15', 'TSF-16', 'TSF-17', 'TSF-18')) {
        Add-Case -Id $id -Case 'VSCode: 候補ポップアップ / 候補選択 / 学習 / Esc' -Status 'SKIP' -Detail $why
    }
}
else {
    $profileDir = Join-Path $env:TEMP 'tsuzuri-tsf-vscode-profile'
    $extDir = Join-Path $env:TEMP 'tsuzuri-tsf-vscode-ext'
    $codeProc = $null
    try {
        Get-Process -Name 'Code' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
        if (Test-Path -LiteralPath $profileDir) { Remove-Item -LiteralPath $profileDir -Recurse -Force -ErrorAction SilentlyContinue }
        Pump 300
        $vscodeTestFile = Join-Path $script:OutDir 'tsf-vscode-editor.txt'
        [System.IO.File]::WriteAllText($vscodeTestFile, '', (New-Object System.Text.UTF8Encoding($false)))
        # 学習辞書をリセットして VSCode フェーズを独立・決定的にする
        if (Test-Path -LiteralPath $learningDefault) { Remove-Item -LiteralPath $learningDefault -Force -ErrorAction SilentlyContinue }
        $codeArgs = "--user-data-dir `"$profileDir`" --extensions-dir `"$extDir`" --new-window --disable-workspace-trust --skip-welcome --skip-release-notes --disable-gpu --locale=en `"$vscodeTestFile`""
        Diag ("starting VSCode: " + $codeExe + " " + $codeArgs)
        [void](Start-Process -FilePath $codeExe -ArgumentList $codeArgs -PassThru)
        $swV = [System.Diagnostics.Stopwatch]::StartNew()
        while ($swV.Elapsed.TotalSeconds -lt 60 -and -not $codeProc) {
            Pump 300
            $codeProc = Get-Process -Name 'Code' -ErrorAction SilentlyContinue |
                Where-Object { $_.MainWindowHandle -ne 0 -and $_.MainWindowTitle -match 'Visual Studio Code' } |
                Select-Object -First 1
        }
        if (-not $codeProc) { throw 'VSCode のウィンドウが見つからない（60 秒待機）' }
        $codeProc.Refresh()
        Diag ("vscode pid=" + $codeProc.Id + " title=" + $codeProc.MainWindowTitle)
        $vscodeFg = Focus-Window -Hwnd $codeProc.MainWindowHandle
        Diag ("vscode foreground=" + $vscodeFg)
        # エディタが開いてタイトルにファイル名が出るまで待つ
        $swV2 = [System.Diagnostics.Stopwatch]::StartNew()
        while ($swV2.Elapsed.TotalSeconds -lt 30) {
            Pump 300
            try { $codeProc.Refresh() } catch { }
            if ($codeProc.HasExited) { break }
            if ($codeProc.MainWindowTitle -match 'tsf-vscode-editor') { break }
        }
        $codeProc.Refresh()
        Diag ("vscode title after wait=" + $codeProc.MainWindowTitle)
        Pump 800
        $vscodeLoaded = $false
        for ($k = 0; $k -lt 30; $k++) {
            $vscodeLoaded = Get-ModuleLoaded -ProcessName 'Code' -ModuleName $DLL_NAME
            if ($vscodeLoaded) { break }
            Pump 200
        }
        Diag ("vscode loaded tsuzuri_tsf.dll=" + $vscodeLoaded)

        function Clear-VscodeText {
            Send-Tap -Vk 0x41 -Modifiers @(0x11); Pump 120
            [void](Send-Raw -Vk 0x2E); Pump 40; [void](Send-Raw -Vk 0x2E -Up); Pump 200
        }
        function Read-VscodeText {
            return (Read-ClipboardAfterSelectAll -Hwnd $codeProc.MainWindowHandle)
        }
        function Invoke-VscodeTyping {
            param([string]$Text)
            [void](Focus-Window -Hwnd $codeProc.MainWindowHandle)
            Clear-VscodeText
            Send-TextVk $Text
            Pump 400
        }

        # --- TSF-11: VSCode で nihongo + Enter → 日本語 ---
        Invoke-VscodeTyping -Text 'nihongo'
        Send-Tap -Vk 0x0D
        Pump 800
        $vEdit1 = Read-VscodeText
        Save-Screenshot -Name 'tsf-vscode-converted.png'
        Diag ("vscode nihongo edit=[" + $vEdit1 + "]")
        Add-Check -Id 'TSF-11' -Case 'VSCode: nihongo + Enter → 確定「日本語」（Code.exe に tsuzuri_tsf.dll ロード）' `
            -Pass ($vscodeLoaded -and ($vEdit1.Trim() -ceq '日本語')) `
            -Expected 'tsuzuri_tsf.dll ロード・clipboard=[日本語]' `
            -Actual ("loaded=" + $vscodeLoaded + " clip=[" + $vEdit1 + "] title=[" + $codeProc.MainWindowTitle + "]")

        # --- TSF-14 + TSF-15: Space で候補ポップアップ → Down → Enter で にほんご ---
        Invoke-VscodeTyping -Text 'nihongo'
        $vWinBefore = [TsfE2ENative]::VisibleWindows()
        Send-Tap -Vk 0x20
        Pump 900
        $vWinAfter = [TsfE2ENative]::VisibleWindows()
        $vNewWin = @()
        foreach ($w in $vWinAfter) { if ($vWinBefore -notcontains $w) { $vNewWin += $w } }
        $vNewWinText = ($vNewWin -join "`n")
        Save-Screenshot -Name 'tsf-vscode-candidates.png'
        Diag ("vscode after Space new windows: [" + $vNewWinText + "]")
        $vPopupObserved = $false
        foreach ($w in $vNewWin) { if ($w -match 'TsuzuriTsfCandidatePopup' -or $w -match 'Tsuzuri: ') { $vPopupObserved = $true } }
        Add-Check -Id 'TSF-14' -Case 'VSCode: Space 変換時に候補ポップアップ（TsuzuriTsfCandidatePopup）が可視ウィンドウとして出る' `
            -Pass $vPopupObserved `
            -Expected 'Space 前後で新規可視ウィンドウ TsuzuriTsfCandidatePopup / タイトルに候補' `
            -Actual ("newWindows=" + $vNewWin.Count + " [" + $vNewWinText + "]") `
            -Detail 'tsf-vscode-candidates.png 参照'
        Send-Tap -Vk 0x28   # Down → 2 番目 にほんご
        Pump 200
        Send-Tap -Vk 0x0D   # Enter
        Pump 800
        $vEdit2 = Read-VscodeText
        Diag ("vscode candidate edit=[" + $vEdit2 + "]")
        Add-Check -Id 'TSF-15' -Case 'VSCode: Space → Down → Enter で 2 番目の候補「にほんご」を確定' `
            -Pass ($vEdit2.Trim() -ceq 'にほんご') `
            -Expected 'にほんご' -Actual ("clip=[" + $vEdit2 + "]")

        # --- TSF-16: 学習辞書に記録 ---
        $vLearnOk = $false; $vLearnDetail = ''
        if (Test-Path -LiteralPath $learningDefault) {
            Copy-Item -LiteralPath $learningDefault -Destination (Join-Path $script:OutDir 'tsuzuri-vscode-learning.json') -Force
            try {
                $vlj = Get-Content -LiteralPath $learningDefault -Raw -Encoding UTF8 | ConvertFrom-Json
                $ventry = $null
                if ($vlj.entries) { $ventry = $vlj.entries.nihongo }
                $hasJp = $false; $hasHira = $false
                if ($ventry) {
                    foreach ($e in $ventry) {
                        if ($e.text -eq '日本語') { $hasJp = $true }
                        if ($e.text -eq 'にほんご') { $hasHira = $true }
                    }
                }
                $vLearnOk = ($hasJp -and $hasHira)
                $vLearnDetail = ($vlj | ConvertTo-Json -Depth 5 -Compress)
            } catch { $vLearnDetail = ("parse err: " + $_) }
        } else { $vLearnDetail = 'learning.json が作られていない' }
        Add-Check -Id 'TSF-16' -Case 'VSCode での確定が学習辞書（%APPDATA%\tsuzuri\learning.json）に記録される（nihongo→日本語 / にほんご）' `
            -Pass $vLearnOk -Expected 'entries.nihongo に 日本語 と にほんご' -Actual $vLearnDetail

        # --- TSF-17: 学習後の再入力で にほんご が優先される ---
        Invoke-VscodeTyping -Text 'nihongo'
        Send-Tap -Vk 0x0D
        Pump 800
        $vEdit3 = Read-VscodeText
        Diag ("vscode after learning edit=[" + $vEdit3 + "]")
        Add-Check -Id 'TSF-17' -Case 'VSCode: 学習後の nihongo + Enter で直前に確定した「にほんご」が優先される' `
            -Pass ($vEdit3.Trim() -ceq 'にほんご') -Expected 'にほんご（学習優先）' -Actual ("clip=[" + $vEdit3 + "]")

        # --- TSF-18: Esc 取消 → 生ローマ字 ---
        Invoke-VscodeTyping -Text 'nihongo'
        Send-Tap -Vk 0x1B
        Pump 250
        Send-Tap -Vk 0x0D
        Pump 800
        $vEdit4 = Read-VscodeText
        Diag ("vscode Esc edit=[" + $vEdit4 + "]")
        Add-Check -Id 'TSF-18' -Case 'VSCode: nihongo + Esc + Enter → 取消で生ローマ字「nihongo」が確定する' `
            -Pass ($vEdit4.Trim() -ceq 'nihongo') -Expected 'nihongo' -Actual ("clip=[" + $vEdit4 + "]")
    }
    catch {
        Add-Case -Id 'TSF-11..18' -Case 'VSCode テストの途中で例外' -Status 'FAIL' -Detail ($_.Exception.Message + ' @ ' + $_.InvocationInfo.PositionMessage)
    }
    finally {
        try { Get-Process -Name 'Code' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue } catch { }
        Pump 400
        try { if (Test-Path -LiteralPath $profileDir) { Remove-Item -LiteralPath $profileDir -Recurse -Force -ErrorAction SilentlyContinue } } catch { }
        try { if (Test-Path -LiteralPath $extDir) { Remove-Item -LiteralPath $extDir -Recurse -Force -ErrorAction SilentlyContinue } } catch { }
    }
}

# ---------------------------------------------------------------------------
# 後片付け
# ---------------------------------------------------------------------------

try {
    if ($origList) { Set-WinUserLanguageList -LanguageList $origList -Force; Diag 'language list restored' }
} catch { Diag ("lang restore err: " + $_) }
if ($script:SwitchedLayout) {
    try {
        Set-ItemProperty -LiteralPath $script:KlPath -Name 'Layout File' -Value $script:OrigLayoutFile
        Diag ("keyboard layout file restored=" + (Get-ItemProperty -LiteralPath $script:KlPath).'Layout File')
    } catch { Diag ("layout restore err: " + $_) }
}
try { Set-WinDefaultInputMethodOverride -InputTip ''; Diag 'default input override cleared' } catch { Diag ("override clear err: " + $_) }
if (-not $KeepRegistered) {
    $up = Start-Process -FilePath $reg -ArgumentList @('/s', '/u', ('"' + $script:Dll + '"')) -Wait -PassThru
    Diag ("regsvr32 /u exit=" + $up.ExitCode)
    Diag ("after unregister: clsKey=" + (Test-Path -LiteralPath $clsKey) + " ctfTipKey=" + (Test-Path -LiteralPath $tipKey))
} else { Diag 'KeepRegistered: skipped regsvr32 /u' }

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
    Timestamp = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
    DllPath   = $script:Dll
    Commit    = $env:GITHUB_SHA
    Summary   = [pscustomobject]@{ Total = $script:Results.Count; Pass = $passCount; Fail = $failCount; Skip = $skipCount }
    Results   = $script:Results.ToArray()
}
[System.IO.File]::WriteAllText($jsonPath, ($meta | ConvertTo-Json -Depth 6), (New-Object System.Text.UTF8Encoding($false)))

$md = @()
$md += '# Tsuzuri TSF TIP E2E 結果（Windows 実機）'
$md += ''
$md += "- 実行日時: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
$md += "- 環境: $($env:COMPUTERNAME) / user=$($env:USERNAME) / PowerShell $($PSVersionTable.PSVersion)"
$md += "- DLL: $($script:Dll) / commit: $($env:GITHUB_SHA)"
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
Write-Host ("TSF E2E: {0} 件中 PASS {1} / FAIL {2} / SKIP {3}" -f $script:Results.Count, $passCount, $failCount, $skipCount)
Write-Host ("report: " + $reportPath)
if ($failCount -gt 0) { exit 1 } else { exit 0 }
