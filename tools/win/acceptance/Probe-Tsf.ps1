#Requires -Version 5.1
<#
  TSF TIP E2E の疎通プローブ（一時的な診断用）。
  - tsuzuri_tsf.dll を regsvr32 で登録
  - ja-JP のユーザー言語リストに Tsuzuri TIP を入れて既定入力方法に設定
  - メモ帳で「nihongo」+ Enter / Esc を打ち、DLL ロード有無・エディタ文字列・
    候補ウィンドウの有無・学習辞書ファイルを記録する
  判定はせず、生の観測値を OutDir\probe.txt に残す。
#>
param(
    [Parameter(Mandatory = $true)][string]$DllPath,
    [string]$OutDir = ''
)
$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }

if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot 'probe-tsf' }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$DllPath = (Resolve-Path -LiteralPath $DllPath).Path

$script:Lines = New-Object System.Collections.Generic.List[string]
function Log {
    param([string]$Msg)
    $script:Lines.Add($Msg)
    Write-Host $Msg
}

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$cs = @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public class TsfProbeNative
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

    public static string GetChildEditTexts(IntPtr parent)
    {
        List<string> list = new List<string>();
        EnumChildWindows(parent, delegate(IntPtr h, IntPtr l) {
            StringBuilder cls = new StringBuilder(256);
            GetClassName(h, cls, 256);
            if (cls.ToString().IndexOf("Edit", StringComparison.OrdinalIgnoreCase) >= 0 || cls.ToString().IndexOf("Rich", StringComparison.OrdinalIgnoreCase) >= 0) {
                StringBuilder sb = new StringBuilder(8192);
                SendMessage(h, 0x000D, (IntPtr)8192, sb);
                list.Add(cls.ToString() + " => [" + sb.ToString() + "]");
            }
            return true;
        }, IntPtr.Zero);
        return string.Join(" ;; ", list.ToArray());
    }

    public static void SetChildEditText(IntPtr parent, string text)
    {
        EnumChildWindows(parent, delegate(IntPtr h, IntPtr l) {
            StringBuilder cls = new StringBuilder(256);
            GetClassName(h, cls, 256);
            if (cls.ToString().IndexOf("Edit", StringComparison.OrdinalIgnoreCase) >= 0) {
                IntPtr p = Marshal.StringToHGlobalUni(text);
                SendMessage(h, 0x000C, IntPtr.Zero, p); // WM_SETTEXT
                Marshal.FreeHGlobal(p);
                          return false;
            }
            return true;
        }, IntPtr.Zero);
    }
}
'@
if (-not ('TsfProbeNative' -as [type])) { Add-Type -TypeDefinition $cs -Language CSharp }
$inputSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][TsfProbeNative+INPUT])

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
    $arr = New-Object 'TsfProbeNative+INPUT[]' 1
    $arr[0] = [TsfProbeNative]::Vk([uint16]$Vk, [bool]$Up)
    return [int][TsfProbeNative]::SendInput(1, $arr, $inputSize)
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
        $scan = [int][TsfProbeNative]::VkKeyScan($ch)
        if ($scan -lt 0) { Log ("VkKeyScan failed: " + $ch); continue }
        $vk = $scan -band 0xFF
        $shift = ((($scan -shr 8) -band 1) -eq 1)
        if ($shift) { Send-Tap -Vk $vk -Modifiers @(0x10) } else { Send-Tap -Vk $vk }
    }
}

function Get-EditText {
    param($Proc)
    try { return [TsfProbeNative]::GetChildEditTexts($Proc.MainWindowHandle) } catch { return "<err: $_>" }
}

function Get-ForegroundTitle {
    $h = [TsfProbeNative]::GetForegroundWindow()
    $sb = New-Object System.Text.StringBuilder 256
    [void][TsfProbeNative]::GetWindowText($h, $sb, 256)
    $cls = New-Object System.Text.StringBuilder 256
    [void][TsfProbeNative]::GetClassName($h, $cls, 256)
    return ("0x{0:x} cls={1} title={2}" -f $h.ToInt64(), $cls.ToString(), $sb.ToString())
}

# ---------------------------------------------------------------------------

Log ("time=" + (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'))
$id = [Security.Principal.WindowsIdentity]::GetCurrent()
$pr = New-Object Security.Principal.WindowsPrincipal($id)
Log ("user=" + $id.Name + " admin=" + $pr.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))
Log ("ps=" + $PSVersionTable.PSVersion + " os=" + [Environment]::OSVersion.VersionString + " session=" + (Get-Process -Id $PID).SessionId)
try { Log ("screen=" + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width + "x" + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height + " interactive=" + [Environment]::UserInteractive) } catch { Log ("screen err: " + $_) }
foreach ($svc in @('TabletInputService', 'TextServicesFramework')) {
    try { $s = Get-Service -Name $svc -ErrorAction Stop; Log ("svc " + $svc + " = " + $s.Status) } catch { Log ("svc " + $svc + " = <not found>") }
}
$ctf = Get-Process -Name ctfmon -ErrorAction SilentlyContinue
Log ("ctfmon=" + $(if ($ctf) { ($ctf | ForEach-Object { $_.Id }) -join ',' } else { 'none' }))

$clsid = '{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}'
$profile = '{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}'
$tip = "0411:$clsid$profile"

# --- regsvr32 ---
$reg = Join-Path $env:WINDIR 'System32\regsvr32.exe'
Log ("dll=" + $DllPath + " exists=" + (Test-Path -LiteralPath $DllPath))
$rp = Start-Process -FilePath $reg -ArgumentList @('/s', ('"' + $DllPath + '"')) -Wait -PassThru
Log ("regsvr32 exit=" + $rp.ExitCode)
foreach ($k in @(
        "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$clsid",
        "HKLM:\SOFTWARE\Classes\CLSID\$clsid",
        "HKLM:\SOFTWARE\Classes\CLSID\$clsid\InprocServer32",
        "HKCU:\SOFTWARE\Microsoft\CTF\TIP\$clsid")) {
    Log ("reg " + $k + " exists=" + (Test-Path -LiteralPath $k))
}
try {
    $v = Get-ItemProperty -LiteralPath "HKLM:\SOFTWARE\Classes\CLSID\$clsid\InprocServer32" -ErrorAction Stop
    Log ("InprocServer32 = " + $v.'(default)' + " ThreadingModel=" + $v.ThreadingModel)
} catch { Log ("InprocServer32 read err: " + $_) }
try {
    $sub = Get-ChildItem -LiteralPath "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$clsid\LanguageProfile" -Recurse -ErrorAction Stop | ForEach-Object { $_.Name }
    Log ("CTF TIP tree: " + (($sub | Select-Object -First 12) -join ' ; '))
} catch { Log ("CTF TIP tree err: " + $_) }

# --- user language list ---
$orig = $null
try {
    $orig = Get-WinUserLanguageList
    Log ("lang before: " + (($orig | ForEach-Object { $_.LanguageTag + "=[" + ($_.InputMethodTips -join ',') + "]" }) -join ' '))
} catch { Log ("lang before err: " + $_) }
try {
    $o = Get-WinDefaultInputMethodOverride -ErrorAction Stop
    Log ("override before: [" + $o.InputTip + "]")
} catch { Log ("override before err: " + $_) }

try {
    $new = New-WinUserLanguageList ja-JP
    $new[0].InputMethodTips.Clear()
    $new[0].InputMethodTips.Add($tip)
    Set-WinUserLanguageList -LanguageList $new -Force
    Log "Set-WinUserLanguageList(ja-JP with Tsuzuri tip) ok"
} catch { Log ("Set-WinUserLanguageList err: " + $_) }
try {
    Set-WinDefaultInputMethodOverride -InputTip $tip
    Log "Set-WinDefaultInputMethodOverride ok"
} catch { Log ("Set-WinDefaultInputMethodOverride err: " + $_) }
try {
    $after = Get-WinUserLanguageList
    Log ("lang after: " + (($after | ForEach-Object { $_.LanguageTag + "=[" + ($_.InputMethodTips -join ',') + "]" }) -join ' '))
    Log ("override after: [" + (Get-WinDefaultInputMethodOverride).InputTip + "]")
} catch { Log ("lang after err: " + $_) }

# --- notepad ---
$env:TSUZURI_LEARNING_ENABLED = 'true'
$env:TSUZURI_LEARNING_PATH = Join-Path $OutDir 'learning.json'
foreach ($n in @('TSUZURI_ENDPOINT', 'TSUZURI_MODEL', 'TSUZURI_PROMPT_FORMAT', 'TSUZURI_ENTER_BEHAVIOR', 'TSUZURI_CONFIG')) {
    Remove-Item -Path ("Env:" + $n) -ErrorAction SilentlyContinue
}
Remove-Item -LiteralPath $env:TSUZURI_LEARNING_PATH -ErrorAction SilentlyContinue

$np = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\notepad.exe') -PassThru
$sw = [System.Diagnostics.Stopwatch]::StartNew()
while ($np.MainWindowHandle -eq [IntPtr]::Zero -and $sw.Elapsed.TotalSeconds -lt 10) { $np.Refresh(); Pump 100 }
Log ("notepad pid=" + $np.Id + " hwnd=0x" + $np.MainWindowHandle.ToInt64().ToString('x') + " title=" + $np.MainWindowTitle)
[void][TsfProbeNative]::ShowWindow($np.MainWindowHandle, 5)
[void][TsfProbeNative]::SetForegroundWindow($np.MainWindowHandle)
Pump 500
Log ("foreground=" + (Get-ForegroundTitle))
try {
    $np.Refresh()
    $mods = $np.Modules | Where-Object { $_.ModuleName -like '*tsuzuri*' } | ForEach-Object { $_.FileName }
    Log ("notepad tsuzuri modules before typing: [" + ($mods -join ',') + "]")
} catch { Log ("module check err: " + $_) }

# clear text
Send-Tap -Vk 0x41 -Modifiers @(0x11)
Pump 100
[void](Send-Raw -Vk 0x2E); Pump 40; [void](Send-Raw -Vk 0x2E -Up); Pump 200
Log ("after clear edit=[" + (Get-EditText $np) + "]")

# type nihongo
$h0 = [TsfProbeNative]::VisibleWindows()
Send-TextVk 'nihongo'
Pump 400
Log ("after typing edit=[" + (Get-EditText $np) + "]")
try {
    $np.Refresh()
    $mods = $np.Modules | Where-Object { $_.ModuleName -like '*tsuzuri*' } | ForEach-Object { $_.FileName }
    Log ("notepad tsuzuri modules after typing: [" + ($mods -join ',') + "]")
} catch { Log ("module check2 err: " + $_) }
$h1 = [TsfProbeNative]::VisibleWindows()
Log ("--- new visible windows after typing ---")
foreach ($w in $h1) { if ($h0 -notcontains $w) { Log ("  NEW " + $w) } }

# Space (start conversion / candidates)
Send-Tap -Vk 0x20
Pump 600
Log ("after Space edit=[" + (Get-EditText $np) + "]")
$h2 = [TsfProbeNative]::VisibleWindows()
Log ("--- new visible windows after Space ---")
foreach ($w in $h2) { if ($h1 -notcontains $w) { Log ("  NEW " + $w) } }

# Enter (commit)
Send-Tap -Vk 0x0D
Pump 800
Log ("after Enter edit=[" + (Get-EditText $np) + "]")

# clipboard read
[System.Windows.Forms.Clipboard]::Clear()
Send-Tap -Vk 0x41 -Modifiers @(0x11)
Pump 100
Send-Tap -Vk 0x43 -Modifiers @(0x11)
Pump 300
try { Log ("clipboard=[" + [System.Windows.Forms.Clipboard]::GetText() + "]") } catch { Log ("clipboard err: " + $_) }

# learning file
if (Test-Path -LiteralPath $env:TSUZURI_LEARNING_PATH) {
    Log ("learning.json exists size=" + (Get-Item -LiteralPath $env:TSUZURI_LEARNING_PATH).Length)
    Log ("learning.json=" + (Get-Content -LiteralPath $env:TSUZURI_LEARNING_PATH -Raw -Encoding UTF8))
} else { Log "learning.json NOT created" }

# --- Esc test ---
try { [TsfProbeNative]::SetChildEditText($np.MainWindowHandle, '') } catch { Log ("settext err: " + $_) }
Pump 300
Log ("after reset edit=[" + (Get-EditText $np) + "]")
Send-TextVk 'nihongo'
Pump 400
Log ("esc-test after typing edit=[" + (Get-EditText $np) + "]")
Send-Tap -Vk 0x1B
Pump 400
Log ("esc-test after Esc edit=[" + (Get-EditText $np) + "]")
Send-Tap -Vk 0x0D
Pump 800
Log ("esc-test after Enter edit=[" + (Get-EditText $np) + "]")
[System.Windows.Forms.Clipboard]::Clear()
Send-Tap -Vk 0x41 -Modifiers @(0x11); Pump 100
Send-Tap -Vk 0x43 -Modifiers @(0x11); Pump 300
try { Log ("esc-test clipboard=[" + [System.Windows.Forms.Clipboard]::GetText() + "]") } catch { Log ("clipboard err2: " + $_) }

# --- cleanup ---
try { if (-not $np.HasExited) { Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue } } catch { }
Pump 200
try { if ($orig) { Set-WinUserLanguageList -LanguageList $orig -Force; Log "lang restored" } } catch { Log ("lang restore err: " + $_) }
try { Set-WinDefaultInputMethodOverride -InputTip '' ; Log "override cleared" } catch { Log ("override clear err: " + $_) }
$up = Start-Process -FilePath $reg -ArgumentList @('/s', '/u', ('"' + $DllPath + '"')) -Wait -PassThru
Log ("regsvr32 /u exit=" + $up.ExitCode)
Log "probe done"

[System.IO.File]::WriteAllLines((Join-Path $OutDir 'probe.txt'), $script:Lines, (New-Object System.Text.UTF8Encoding($false)))
