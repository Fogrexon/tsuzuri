#Requires -Version 5.1
<#
.SYNOPSIS
  Tsuzuri のタスクトレイ常駐と設定画面（T-10）の Windows 実機 E2E テスト。

.DESCRIPTION
  1. tsuzuri-win.exe --settings で設定ウィンドウ（TsuzuriSettingsWindowClass）が開くことを確認し、
     コントロール一式（Edit/ComboBox/CheckBox/Button/ラベル）と未設定時の初期値・警告文言を検査する
  2. 設定画面で値（リモートエンドポイント・ダミー API キー等）を変更して保存し、確認ダイアログの内容と
     %APPDATA%\tsuzuri\tsuzuri.toml への反映、再起動（--settings 再実行）後の読み込み、キャンセル時の不変を確認する
  3. 常駐起動（--config tray-test.toml）でトレイホストウィンドウ（TsuzuriTrayHostClass）と
     Shell_NotifyIcon 登録（Shell_NotifyIconGetRect が S_OK・画面内の矩形）を確認する
  4. トレイメニューを開き、項目（モード切替・設定を開く・終了）とモード切替を確認する
  5. トレイから設定画面を開き、キャンセルで閉じても常駐プロセスとトレイが生存することを確認する
  6. 終了コマンドで正常終了（exit 0）し、ウィンドウ・トレイアイコンが残らないことを確認する

  PowerShell 5.1（powershell.exe -STA -File）想定。既定設定ファイルはバックアップ・復元する。
  結果: OutDir\results.json / results.csv / report.md / diagnostics.txt / *.png / *.log
#>
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [string]$OutDir = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }

if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot 'results-tray-settings' }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$script:OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$script:Exe = (Resolve-Path -LiteralPath $ExePath).Path

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$cs = @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public class TraySettingsNative
{
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct NOTIFYICONIDENTIFIER { public uint cbSize; public IntPtr hWnd; public uint uID; public Guid guidItem; }

    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumWindowsProc cb, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, StringBuilder l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, string l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr GetMenu(IntPtr h);
    [DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr hMenu);
    [DllImport("user32.dll")] public static extern uint GetMenuItemID(IntPtr hMenu, int pos);
    [DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr hMenu, uint id, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetMenuString(IntPtr hMenu, uint uIDItem, StringBuilder sb, int max, uint flags);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("shell32.dll")] public static extern int Shell_NotifyIconGetRect(ref NOTIFYICONIDENTIFIER id, out RECT r);

    public const uint WM_SETTEXT = 0x000C;
    public const uint WM_GETTEXT = 0x000D;
    public const uint WM_GETTEXTLENGTH = 0x000E;
    public const uint WM_COMMAND = 0x0111;
    public const uint BM_GETCHECK = 0x00F0;
    public const uint BM_SETCHECK = 0x00F1;
    public const uint BM_CLICK = 0x00F5;
    public const uint CB_GETCURSEL = 0x0147;
    public const uint CB_SETCURSEL = 0x014E;
    public const uint EM_GETPASSWORDCHAR = 0x00D2;
    public const uint MN_GETHMENU = 0x01E1;
    public const uint MF_BYPOSITION = 0x0400;
    public const uint WM_APP = 0x8000;
    public const uint WM_TRAY_ICON = WM_APP + 101;
    public const uint WM_RBUTTONUP = 0x0205;
    public const uint WM_CANCELMODE = 0x001F;

    public class WinInfo
    {
        public IntPtr Hwnd; public uint Pid; public string Class; public string Title;
        public bool Visible; public bool Enabled; public int Left, Top, Right, Bottom;
        public override string ToString() { return Hwnd.ToInt64() + "|" + Pid + "|" + Class + "|" + Title + "|visible=" + Visible; }
    }

    public class CtrlInfo
    {
        public IntPtr Hwnd; public int Id; public string Class; public string Text;
        public bool Visible; public bool Enabled; public int Left, Top, Right, Bottom;
        public int Check; public int ComboIndex;
        public override string ToString() { return "id=" + Id + " " + Class + " text=[" + Text + "] visible=" + Visible; }
    }

    public static string ClassOf(IntPtr h) { var sb = new StringBuilder(256); GetClassName(h, sb, sb.Capacity); return sb.ToString(); }
    public static string TitleOf(IntPtr h) { var sb = new StringBuilder(512); GetWindowText(h, sb, sb.Capacity); return sb.ToString(); }

    public static string ControlText(IntPtr h)
    {
        int n = (int)SendMessage(h, WM_GETTEXTLENGTH, IntPtr.Zero, IntPtr.Zero);
        if (n <= 0) return string.Empty;
        var sb = new StringBuilder(n + 2);
        SendMessage(h, WM_GETTEXT, (IntPtr)(n + 2), sb);
        return sb.ToString();
    }
    public static void SetText(IntPtr h, string text) { SendMessage(h, WM_SETTEXT, IntPtr.Zero, text); }
    public static bool PostCommand(IntPtr h, int id) { return PostMessage(h, WM_COMMAND, (IntPtr)id, IntPtr.Zero); }
    public static bool PostClick(IntPtr h) { return PostMessage(h, BM_CLICK, IntPtr.Zero, IntPtr.Zero); }
    public static int GetCheck(IntPtr h) { return (int)SendMessage(h, BM_GETCHECK, IntPtr.Zero, IntPtr.Zero); }
    public static void SetCheck(IntPtr h, bool on) { SendMessage(h, BM_SETCHECK, (IntPtr)(on ? 1 : 0), IntPtr.Zero); }
    public static int GetComboIndex(IntPtr h) { return (int)SendMessage(h, CB_GETCURSEL, IntPtr.Zero, IntPtr.Zero); }
    public static void SetComboIndex(IntPtr h, int idx) { SendMessage(h, CB_SETCURSEL, (IntPtr)idx, IntPtr.Zero); }
    public static int GetPasswordChar(IntPtr h) { return (int)SendMessage(h, EM_GETPASSWORDCHAR, IntPtr.Zero, IntPtr.Zero); }
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int n);
    public static bool HasPasswordStyle(IntPtr h) { return ((GetWindowLongPtr(h, -16).ToInt64()) & 0x0020) != 0; }

    private static WinInfo MakeWin(IntPtr h)
    {
        var wi = new WinInfo();
        wi.Hwnd = h; uint pid; GetWindowThreadProcessId(h, out pid); wi.Pid = pid;
        wi.Class = ClassOf(h); wi.Title = TitleOf(h); wi.Visible = IsWindowVisible(h); wi.Enabled = IsWindowEnabled(h);
        RECT r; if (GetWindowRect(h, out r)) { wi.Left = r.Left; wi.Top = r.Top; wi.Right = r.Right; wi.Bottom = r.Bottom; }
        return wi;
    }

    public static WinInfo[] TopWindows(uint pid)
    {
        var list = new List<WinInfo>();
        EnumWindows(delegate(IntPtr h, IntPtr l) {
            uint wpid; GetWindowThreadProcessId(h, out wpid);
            if (pid == 0 || wpid == pid) list.Add(MakeWin(h));
            return true;
        }, IntPtr.Zero);
        return list.ToArray();
    }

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

    public static CtrlInfo[] Children(IntPtr parent)
    {
        var list = new List<CtrlInfo>();
        EnumChildWindows(parent, delegate(IntPtr h, IntPtr l) {
            var ci = new CtrlInfo();
            ci.Hwnd = h; ci.Id = GetDlgCtrlID(h); ci.Class = ClassOf(h); ci.Text = ControlText(h);
            ci.Visible = IsWindowVisible(h); ci.Enabled = IsWindowEnabled(h);
            ci.Check = -1; ci.ComboIndex = -1;
            RECT r; if (GetWindowRect(h, out r)) { ci.Left = r.Left; ci.Top = r.Top; ci.Right = r.Right; ci.Bottom = r.Bottom; }
            if (ci.Class == "Button") ci.Check = GetCheck(h);
            if (ci.Class == "ComboBox") ci.ComboIndex = GetComboIndex(h);
            list.Add(ci); return true;
        }, IntPtr.Zero);
        return list.ToArray();
    }

    public static string TrayIconInfo(IntPtr hwnd, uint id)
    {
        var nid = new NOTIFYICONIDENTIFIER();
        nid.cbSize = (uint)Marshal.SizeOf(typeof(NOTIFYICONIDENTIFIER));
        nid.hWnd = hwnd; nid.uID = id; nid.guidItem = Guid.Empty;
        RECT r;
        int hr = Shell_NotifyIconGetRect(ref nid, out r);
        if (hr == 0) return "hr=0x00000000|rect=" + r.Left + "," + r.Top + "," + r.Right + "," + r.Bottom;
        return "hr=0x" + hr.ToString("X8") + "|rect=";
    }

    public static string[] MenuItems(IntPtr menuWnd)
    {
        var outList = new List<string>();
        IntPtr hMenu = SendMessage(menuWnd, MN_GETHMENU, IntPtr.Zero, IntPtr.Zero);
        if (hMenu == IntPtr.Zero) hMenu = GetMenu(menuWnd);
        if (hMenu == IntPtr.Zero) { outList.Add("<no menu handle>"); return outList.ToArray(); }
        int count = GetMenuItemCount(hMenu);
        for (int i = 0; i < count; i++)
        {
            uint state = GetMenuState(hMenu, (uint)i, MF_BYPOSITION);
            uint id = GetMenuItemID(hMenu, i);
            var sb = new StringBuilder(512);
            GetMenuString(hMenu, (uint)i, sb, sb.Capacity, MF_BYPOSITION);
            bool grayed = ((state & 0x0003) != 0);
            outList.Add(i + "|id=" + id + "|state=0x" + state.ToString("X") + "|grayed=" + grayed + "|text=" + sb.ToString());
        }
        return outList.ToArray();
    }

    [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr h);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr h, IntPtr hdc);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr hdc, IntPtr obj);
    [DllImport("gdi32.dll", CharSet = CharSet.Unicode)] public static extern bool GetTextExtentPoint32W(IntPtr hdc, string s, int c, out SIZE size);
    [StructLayout(LayoutKind.Sequential)] public struct SIZE { public int cx, cy; }

    // コントロールのテキストがクライアント領域に収まるか（見切れていないか）を測る。
    public static string TextFit(IntPtr ctrl)
    {
        string text = ControlText(ctrl);
        IntPtr hfont = SendMessage(ctrl, 0x0031, IntPtr.Zero, IntPtr.Zero); // WM_GETFONT
        IntPtr hdc = GetDC(ctrl);
        RECT cr; GetClientRect(ctrl, out cr);
        int cw = Math.Max(1, cr.Right - cr.Left), ch = Math.Max(1, cr.Bottom - cr.Top);
        IntPtr old = IntPtr.Zero;
        if (hfont != IntPtr.Zero) old = SelectObject(hdc, hfont);
        SIZE sz;
        GetTextExtentPoint32W(hdc, text, text.Length, out sz);
        if (hfont != IntPtr.Zero) SelectObject(hdc, old);
        ReleaseDC(ctrl, hdc);
        int lineH = Math.Max(1, sz.cy);
        int lines = Math.Max(1, (int)Math.Ceiling((double)sz.cx / cw));
        bool fits = (sz.cx <= cw) || (lines * lineH <= ch);
        return "text=" + sz.cx + "x" + sz.cy + " client=" + cw + "x" + ch + " lines=" + lines + " fits=" + fits;
    }

    public static bool PostTrayRightClick(IntPtr trayHwnd)
    {
        return PostMessage(trayHwnd, WM_TRAY_ICON, IntPtr.Zero, (IntPtr)WM_RBUTTONUP);
    }
    public static bool PostCancelMode(IntPtr h)
    {
        return PostMessage(h, WM_CANCELMODE, IntPtr.Zero, IntPtr.Zero);
    }
    public static void PressKey(byte vk)
    {
        keybd_event(vk, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(40);
        keybd_event(vk, 0, 2, UIntPtr.Zero);
    }
    public static void ClickAt(int x, int y)
    {
        SetCursorPos(x, y);
        System.Threading.Thread.Sleep(60);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(40);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
    }
}
'@
if (-not ('TraySettingsNative' -as [type])) { Add-Type -TypeDefinition $cs -Language CSharp }

# ---------------------------------------------------------------------------
# 共通ヘルパー
# ---------------------------------------------------------------------------

$script:Diag = New-Object System.Collections.Generic.List[string]
$script:Results = New-Object System.Collections.Generic.List[object]
$script:Procs = New-Object System.Collections.Generic.List[object]
$script:LifecycleOk = $true
$script:DefaultConfigPath = Join-Path $env:APPDATA 'tsuzuri\tsuzuri.toml'
$script:TrayConfigPath = Join-Path $script:OutDir 'tray-test.toml'

$WARN_TEXT = '注意: リモートエンドポイント（外部 URL）設定時は、打鍵内容（読み・文脈）が外部サーバーへ送信されます。未設定時はオフライン FixedDummy で動作します。'
$HINT_KEYWORD = 'zenz-v3.2-small-tsuzuri-typo'
$DUMMY_API_KEY = ('sk-' + 'dummy-not-a-real-key-0000')
$REMOTE_ENDPOINT = 'https://remote.example.invalid/v1'
$DUMMY_MODEL = 'dummy-model-t10'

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

function Start-TestProcess {
    param([string]$Tag, [string[]]$ArgList)
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $script:Exe
    $quoted = @()
    foreach ($a in $ArgList) {
        if ($a -match '[\s"]') { $quoted += ('"' + ($a -replace '"', '\"') + '"') } else { $quoted += $a }
    }
    $psi.Arguments = ($quoted -join ' ')
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
    $proc = [System.Diagnostics.Process]::Start($psi)
    $entry = @{
        Tag = $Tag
        Proc = $proc
        OutTask = $proc.StandardOutput.ReadToEndAsync()
        ErrTask = $proc.StandardError.ReadToEndAsync()
        Logged = $false
    }
    $script:Procs.Add($entry)
    return $entry
}

function Complete-ProcLogs {
    param($Entry)
    if ($Entry.Logged) { return }
    $Entry.Logged = $true
    try {
        if ($Entry.OutTask.Wait(3000)) {
            [System.IO.File]::WriteAllText((Join-Path $script:OutDir ($Entry.Tag + '.stdout.log')), $Entry.OutTask.Result, (New-Object System.Text.UTF8Encoding($false)))
        }
    } catch { }
    try {
        if ($Entry.ErrTask.Wait(3000)) {
            [System.IO.File]::WriteAllText((Join-Path $script:OutDir ($Entry.Tag + '.stderr.log')), $Entry.ErrTask.Result, (New-Object System.Text.UTF8Encoding($false)))
        }
    } catch { }
}

function Wait-ProcExit {
    param($Entry, [int]$TimeoutMs = 8000)
    $ok = $Entry.Proc.WaitForExit($TimeoutMs)
    if ($ok) { Complete-ProcLogs -Entry $Entry }
    return $ok
}

function Stop-TestProcess {
    param($Entry)
    try {
        if (-not $Entry.Proc.HasExited) { $Entry.Proc.Kill(); [void]$Entry.Proc.WaitForExit(3000) }
    } catch { }
    Complete-ProcLogs -Entry $Entry
}

function Wait-TopWindow {
    param([int]$ProcId, [string]$ClassName = '', [string]$TitleContains = '', [int]$TimeoutMs = 8000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [TraySettingsNative]::FindTopWindow([uint32]$ProcId, $ClassName, $TitleContains)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 100
    }
    return [IntPtr]::Zero
}

function Wait-WindowGone {
    param([IntPtr]$Hwnd, [int]$TimeoutMs = 5000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        if (-not [TraySettingsNative]::IsWindow($Hwnd)) { return $true }
        Start-Sleep -Milliseconds 100
    }
    return (-not [TraySettingsNative]::IsWindow($Hwnd))
}

function Wait-SettingsControls {
    param([IntPtr]$Hwnd, [int]$TimeoutMs = 8000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $c = Get-Controls -Hwnd $Hwnd
        if ($null -ne (Get-ControlById -Controls $c -Id 201)) { return $c }
        Start-Sleep -Milliseconds 100
    }
    return (Get-Controls -Hwnd $Hwnd)
}

function Wait-DialogControls {
    param([IntPtr]$Hwnd, [int]$TimeoutMs = 5000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $c = Get-Controls -Hwnd $Hwnd
        $hasStatic = $false; $hasButton = $false
        foreach ($x in $c) {
            if ($x.Class -eq 'Static' -and ([string]$x.Text).Trim() -ne '') { $hasStatic = $true }
            if ($x.Class -eq 'Button') { $hasButton = $true }
        }
        if ($hasStatic -and $hasButton) { return $c }
        Start-Sleep -Milliseconds 100
    }
    return (Get-Controls -Hwnd $Hwnd)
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

function Save-Crop {
    param([string]$Name, [int]$X, [int]$Y, [int]$W, [int]$H)
    try {
        $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $x0 = [Math]::Max(0, $X); $y0 = [Math]::Max(0, $Y)
        $x1 = [Math]::Min($bounds.Width, $X + $W); $y1 = [Math]::Min($bounds.Height, $Y + $H)
        $cw = $x1 - $x0; $ch = $y1 - $y0
        if ($cw -le 0 -or $ch -le 0) { Diag ("crop empty: " + $Name); return }
        $bmp = New-Object System.Drawing.Bitmap($cw, $ch)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($x0, $y0, 0, 0, (New-Object System.Drawing.Size($cw, $ch)))
        $bmp.Save((Join-Path $script:OutDir $Name), [System.Drawing.Imaging.ImageFormat]::Png)
        $g.Dispose(); $bmp.Dispose()
        Diag ("crop saved: " + $Name)
    } catch { Diag ("crop failed: " + $_) }
}

function Get-Controls { param([IntPtr]$Hwnd) return [TraySettingsNative]::Children($Hwnd) }

function Get-ControlById {
    param($Controls, [int]$Id)
    foreach ($c in $Controls) { if ([int]$c.Id -eq $Id) { return $c } }
    return $null
}

function Get-LabelTexts {
    param($Controls)
    $list = New-Object System.Collections.Generic.List[string]
    foreach ($c in $Controls) { if ($c.Class -eq 'Static') { $list.Add([string]$c.Text) } }
    return $list.ToArray()
}

function Get-ChildTextById {
    param($Controls, [int]$Id)
    $c = Get-ControlById -Controls $Controls -Id $Id
    if ($null -eq $c) { return '<missing>' }
    return [string]$c.Text
}

function Get-FileSha {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return '<missing>' }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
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
        $inner = $inner.Replace('\\', '\').Replace('\"', '"')
        return $inner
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

function Get-TrayMenuWindow {
    param([int]$ProcId)
    $wins = [TraySettingsNative]::TopWindows([uint32]$ProcId)
    foreach ($w in $wins) { if ($w.Class -eq '#32768') { return $w } }
    return $null
}

function Wait-TrayMenuWindow {
    param([int]$ProcId, [int]$TimeoutMs = 5000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $w = Get-TrayMenuWindow -ProcId $ProcId
        if ($null -ne $w) { return $w }
        Start-Sleep -Milliseconds 100
    }
    return $null
}

function Open-TrayMenu {
    param([IntPtr]$TrayHwnd, [int]$ProcId, [int]$TimeoutMs = 5000)
    [void][TraySettingsNative]::PostTrayRightClick($TrayHwnd)
    return (Wait-TrayMenuWindow -ProcId $ProcId -TimeoutMs $TimeoutMs)
}

function Close-TrayMenu {
    param([IntPtr]$TrayHwnd, [int]$ProcId)
    [TraySettingsNative]::PressKey(0x1B)
    Start-Sleep -Milliseconds 400
    if ($null -ne (Get-TrayMenuWindow -ProcId $ProcId)) {
        Diag 'menu still open after Escape; clicking outside'
        [TraySettingsNative]::ClickAt(1015, 10)
        Start-Sleep -Milliseconds 500
    }
    if ($null -ne (Get-TrayMenuWindow -ProcId $ProcId)) {
        Diag 'menu still open after click; PostMessage(WM_CANCELMODE)'
        [void][TraySettingsNative]::PostCancelMode($TrayHwnd)
        Start-Sleep -Milliseconds 500
    }
    return ($null -eq (Get-TrayMenuWindow -ProcId $ProcId))
}

function Get-MenuItemMap {
    param($MenuWin)
    $map = @{}
    $raw = [TraySettingsNative]::MenuItems($MenuWin.Hwnd)
    foreach ($line in $raw) {
        if ($line -match '^\d+\|id=(\d+)\|state=(0x[0-9A-Fa-f]+)\|grayed=(\w+)\|text=(.*)$') {
            $map[[int]$Matches[1]] = $Matches[4]
        }
    }
    return $map
}

function Format-ControlsSummary {
    param($Controls)
    $parts = @()
    foreach ($c in $Controls) {
        if ($c.Id -gt 0) { $parts += ("{0}:{1}=[{2}]" -f $c.Id, $c.Class, $c.Text) }
    }
    return ($parts -join ' ; ')
}

# ---------------------------------------------------------------------------
# 環境準備
# ---------------------------------------------------------------------------

Diag ("time=" + (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'))
$idn = [Security.Principal.WindowsIdentity]::GetCurrent()
$prin = New-Object Security.Principal.WindowsPrincipal($idn)
Diag ("user=" + $idn.Name + " admin=" + $prin.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) +
    " ps=" + $PSVersionTable.PSVersion + " session=" + (Get-Process -Id $PID).SessionId +
    " interactive=" + [Environment]::UserInteractive)
try { Diag ("screen=" + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width + "x" + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height) } catch { }
Diag ("exe=" + $script:Exe + " commit=" + $env:GITHUB_SHA)
Diag ("default_config=" + $script:DefaultConfigPath)
Diag ("tray_config=" + $script:TrayConfigPath)

$script:AppVersion = ''
try {
    $verOut = (& $script:Exe --version 2>&1 | Out-String).Trim()
    Diag ("--version output=[" + $verOut + "]")
    if ($verOut -match 'tsuzuri-win\s+(\d+\.\d+\.\d+)') { $script:AppVersion = $Matches[1] }
} catch { Diag ("--version failed: " + $_) }
if (-not $script:AppVersion) {
    Write-Host 'T-10 ABORT: could not determine app version from --version (exit 2)'
    exit 2
}

$existing = @(Get-Process -Name 'tsuzuri-win' -ErrorAction SilentlyContinue)
if ($existing.Count -gt 0) {
    $ids = ($existing | ForEach-Object { $_.Id }) -join ','
    Diag ("既存の tsuzuri-win プロセスが稼働中です (pid=" + $ids + ")。トレイ試験は単一インスタンス制約のため中止します（終了してから再実行してください）")
    Write-Host 'T-10 ABORT: existing tsuzuri-win process is running (exit 2)'
    exit 2
}

# テスト用に TSUZURI_* 環境変数を消す（既定設定・既定値で動かす）
$envNames = @('TSUZURI_API_KEY', 'TSUZURI_CONFIG', 'TSUZURI_ENDPOINT', 'TSUZURI_ENTER_BEHAVIOR',
    'TSUZURI_LEARNING_ENABLED', 'TSUZURI_LEARNING_PATH', 'TSUZURI_MAX_TOKENS', 'TSUZURI_MODEL',
    'TSUZURI_PROMPT_FORMAT', 'TSUZURI_SIDECAR_BIN', 'TSUZURI_SIDECAR_ENABLED', 'TSUZURI_SIDECAR_HOST',
    'TSUZURI_SIDECAR_MODEL_PATH', 'TSUZURI_SIDECAR_MODEL_SHA256', 'TSUZURI_SIDECAR_MODEL_URL',
    'TSUZURI_SIDECAR_PORT', 'TSUZURI_TEMPERATURE', 'TSUZURI_TIMEOUT_MS',
    'TSUZURI_TEST_ACCEPT_INJECTED', 'TSUZURI_TEST_TRACE', 'TSUZURI_TEST_TRACE_LOG')
foreach ($n in $envNames) { Remove-Item -Path ("Env:" + $n) -ErrorAction SilentlyContinue }

$script:ConfigBackup = $null
$script:DefaultConfigExisted = Test-Path -LiteralPath $script:DefaultConfigPath
if ($script:DefaultConfigExisted) {
    $script:ConfigBackup = Join-Path $env:TEMP ('tsuzuri-config-backup-' + [guid]::NewGuid().ToString('N') + '.toml')
    Copy-Item -LiteralPath $script:DefaultConfigPath -Destination $script:ConfigBackup -Force
    Diag ("既存の tsuzuri.toml をバックアップしました: " + $script:ConfigBackup)
}
if (Test-Path -LiteralPath $script:DefaultConfigPath) { Remove-Item -LiteralPath $script:DefaultConfigPath -Force }

$failCount = 0; $skipCount = 0; $passCount = 0
try {

# ===========================================================================
# パート A: 設定画面（--settings）
# ===========================================================================

# --- T-10-01: 未設定状態で設定画面が開く ---
$p1 = Start-TestProcess -Tag 't10-settings-default' -ArgList @('--settings')
$h1 = Wait-TopWindow -ProcId $p1.Proc.Id -ClassName 'TsuzuriSettingsWindowClass' -TimeoutMs 10000
$open1 = ($h1 -ne [IntPtr]::Zero)
if (-not $open1) { $script:LifecycleOk = $false }
$win1 = $null
if ($open1) { $win1 = [TraySettingsNative]::TopWindows([uint32]$p1.Proc.Id) | Where-Object { $_.Hwnd -eq $h1 } | Select-Object -First 1 }
$w1w = 0; $w1h = 0; $w1title = ''; $w1class = ''; $w1vis = $false
if ($open1 -and $win1) {
    $w1w = $win1.Right - $win1.Left; $w1h = $win1.Bottom - $win1.Top
    $w1title = $win1.Title; $w1class = $win1.Class; $w1vis = $win1.Visible
    Diag ("T-10-01 window rect={0},{1},{2},{3} size={4}x{5}" -f $win1.Left, $win1.Top, $win1.Right, $win1.Bottom, $w1w, $w1h)
} else {
    Diag 'T-10-01 settings window not found'
}
$expectedTitle1 = "Tsuzuri 設定 — v$($script:AppVersion)"
$scr1 = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$win1Inside = ($open1 -and $win1 -and $win1.Left -ge 0 -and $win1.Top -ge 0 -and $win1.Right -le $scr1.Right -and $win1.Bottom -le $scr1.Bottom)
Add-Check -Id 'T-10-01' -Case ("--settings で設定ウィンドウが開く（クラス TsuzuriSettingsWindowClass / タイトル Tsuzuri 設定 — v$($script:AppVersion) / 可視）") `
    -Pass ($open1 -and ($w1class -eq 'TsuzuriSettingsWindowClass') -and ($w1title -eq $expectedTitle1) -and $w1vis -and ($w1w -ge 600) -and ($w1h -ge 560) -and $win1Inside) `
    -Expected ("可視ウィンドウ 640x680 前後、タイトル [$expectedTitle1]、画面内") `
    -Actual ("open=$open1 class=[$w1class] title=[$w1title] visible=$w1vis size=${w1w}x${w1h} inside=$win1Inside")

if ($open1) {
    $c1 = Wait-SettingsControls -Hwnd $h1
    Diag ("T-10-01 controls: " + (Format-ControlsSummary $c1))
    $labels1 = Get-LabelTexts -Controls $c1
    Save-Screenshot -Name 't10-settings-default.png'

    # --- T-10-18: 設定画面のバージョン表示（タイトル・ID=117・ID=116） ---
    $expectedVerLabel = "バージョン: v$($script:AppVersion)"
    $c117 = Get-ControlById -Controls $c1 -Id 117
    $c116 = Get-ControlById -Controls $c1 -Id 116
    $verTitleOk = ($w1title -eq $expectedTitle1)
    $verLabelOk = ($null -ne $c117 -and $c117.Visible -and ($c117.Text -eq $expectedVerLabel))
    $verStatusOk = ($null -ne $c116 -and $c116.Visible -and ($c116.Text -match ('現在: v' + [regex]::Escape($script:AppVersion))))
    $fitOk = $true; $fitDetail = @()
    foreach ($vc in @($c117, $c116)) {
        if ($null -eq $vc) { $fitOk = $false; $fitDetail += 'missing'; continue }
        $inside = ($vc.Left -ge $win1.Left -and $vc.Top -ge $win1.Top -and $vc.Right -le $win1.Right -and $vc.Bottom -le $win1.Bottom)
        $fit = [TraySettingsNative]::TextFit($vc.Hwnd)
        if (-not $inside -or ($fit -notmatch 'fits=True')) { $fitOk = $false }
        $fitDetail += ("id=$($vc.Id) inside=$inside " + $fit)
    }
    $c117Text = if ($c117) { $c117.Text } else { 'missing' }
    $c116Text = if ($c116) { $c116.Text } else { 'missing' }
    Add-Check -Id 'T-10-18' -Case ("設定画面に現在版が表示される（タイトル・ID=117 [$expectedVerLabel]・ID=116 に 現在: v$($script:AppVersion)、画面内で見切れなし）") `
        -Pass ($verTitleOk -and $verLabelOk -and $verStatusOk -and $fitOk) `
        -Expected ("タイトル [$expectedTitle1] / 117 [$expectedVerLabel] / 116 に 現在: v$($script:AppVersion) / 各コントロールが画面内・fits=True") `
        -Actual ("titleOk=$verTitleOk labelOk=$verLabelOk statusOk=$verStatusOk fitOk=$fitOk label=[" + $c117Text + "] status=[" + $c116Text + "]") `
        -Detail ($fitDetail -join ' ;; ')

    # --- T-10-02: コントロール一式 ---
    $editIds = @(101, 102, 104, 106, 107, 108, 109, 110, 111)
    $editOk = $true; $editDetail = @()
    foreach ($eid in $editIds) {
        $ec = Get-ControlById -Controls $c1 -Id $eid
        if ($null -eq $ec -or $ec.Class -ne 'Edit') { $editOk = $false; $editDetail += ("$eid=missing") } else { $editDetail += ("$eid=Edit") }
    }
    $c103 = Get-ControlById -Controls $c1 -Id 103
    $c113 = Get-ControlById -Controls $c1 -Id 113
    $c105 = Get-ControlById -Controls $c1 -Id 105
    $c112 = Get-ControlById -Controls $c1 -Id 112
    $c201 = Get-ControlById -Controls $c1 -Id 201
    $c202 = Get-ControlById -Controls $c1 -Id 202
    $comboOk = ($null -ne $c103 -and $c103.Class -eq 'ComboBox' -and $null -ne $c113 -and $c113.Class -eq 'ComboBox')
    $checkOk = ($null -ne $c105 -and $c105.Class -eq 'Button' -and $null -ne $c112 -and $c112.Class -eq 'Button')
    $btnOk = ($null -ne $c201 -and $c201.Text -eq '保存' -and $null -ne $c202 -and $c202.Text -eq 'キャンセル')
    $requiredLabels = @('エンドポイント URL:', 'モデル名:', 'プロンプト形式:', 'API キー (任意):',
        'llama-server パス:', 'モデル GGUF パス:', 'モデル DL URL (任意):', '期待 SHA-256 (任意):',
        'サイドカーポート:', '追加引数:', 'Enter 動作:', ('保存先: ' + $script:DefaultConfigPath))
    $missingLabels = @()
    foreach ($rl in $requiredLabels) { if ($labels1 -notcontains $rl) { $missingLabels += $rl } }
    $labelOk = ($missingLabels.Count -eq 0)
    Add-Check -Id 'T-10-02' -Case '設定画面にコントロール一式がある（Edit 9 個 / Combo 2 / Check 2 / 保存・キャンセル / ラベル、保存先表示）' `
        -Pass ($editOk -and $comboOk -and $checkOk -and $btnOk -and $labelOk) `
        -Expected ('Edit(' + ($editIds -join ',') + '), Combo 103/113, Check 105/112, Button 保存/キャンセル, ラベル ' + $requiredLabels.Count + ' 種') `
        -Actual ("edits=" + ($editDetail -join ',') + " comboOk=$comboOk checkOk=$checkOk btnOk=$btnOk missingLabels=[" + ($missingLabels -join ' ; ') + "]") `
        -Detail ("labels=" + ($labels1 -join ' | '))
} else {
    Add-Case -Id 'T-10-02' -Case '設定画面にコントロール一式がある（Edit 9 個 / Combo 2 / Check 2 / 保存・キャンセル / ラベル、保存先表示）' -Status 'FAIL' -Actual 'window not open'
}

if ($open1 -and $null -ne $c1) {
    # --- T-10-03: 未設定時の初期値（既定値の埋め込みなし） ---
    $defaultVals = @()
    foreach ($eid in @(101, 102, 104, 106, 107, 108, 109, 110, 111)) {
        $defaultVals += (Get-ChildTextById -Controls $c1 -Id $eid)
    }
    $allEmpty = (@($defaultVals | Where-Object { $_ -ne '' }).Count -eq 0)
    $check105 = if ($null -ne $c105) { [int]$c105.Check } else { -1 }
    $check112 = if ($null -ne $c112) { [int]$c112.Check } else { -1 }
    $combo103 = if ($null -ne $c103) { [int]$c103.ComboIndex } else { -1 }
    $combo113 = if ($null -ne $c113) { [int]$c113.ComboIndex } else { -1 }
    $initOk = $allEmpty -and ($check105 -eq 0) -and ($check112 -eq 1) -and ($combo103 -eq 0) -and ($combo113 -eq 0)
    Add-Check -Id 'T-10-03' -Case '未設定時は全入力欄が空・既定値の埋め込みなし（sidecar OFF / learning ON / combo 0,0）' `
        -Pass $initOk -Expected '全 Edit 空 / 105=0 / 112=1 / 103=0 / 113=0' `
        -Actual ("empty=$allEmpty texts=[" + ($defaultVals -join '|') + "] check105=$check105 check112=$check112 combo103=$combo103 combo113=$combo113")

    # --- T-10-04: リモート送信注意・推奨例ラベルの表示 ---
    $warnCtrl = $null
    foreach ($c in $c1) { if ($c.Class -eq 'Static' -and $c.Text -eq $WARN_TEXT) { $warnCtrl = $c; break } }
    $hintCtrl = $null
    foreach ($c in $c1) { if ($c.Class -eq 'Static' -and ([string]$c.Text).Contains($HINT_KEYWORD)) { $hintCtrl = $c; break } }
    $warnVisible = ($null -ne $warnCtrl -and $warnCtrl.Visible -and $warnCtrl.Right -gt $warnCtrl.Left -and $warnCtrl.Bottom -gt $warnCtrl.Top)
    $hintVisible = ($null -ne $hintCtrl -and $hintCtrl.Visible -and ([string]$hintCtrl.Text).Contains('手動設定してください'))
    $warnInside = $false
    if ($warnVisible -and $win1) { $warnInside = ($warnCtrl.Left -ge $win1.Left -and $warnCtrl.Right -le $win1.Right -and $warnCtrl.Top -ge $win1.Top -and $warnCtrl.Bottom -le $win1.Bottom) }
    Add-Check -Id 'T-10-04' -Case 'リモート設定時の外部送信注意と推奨例ラベルが画面に表示されている（固定の既定値は欄に埋め込まない）' `
        -Pass ($warnVisible -and $hintVisible -and $warnInside) `
        -Expected '注意文言ラベル（外部サーバーへ送信）と推奨例ラベルが可視・ウィンドウ内' `
        -Actual ("warnFound=$(($null -ne $warnCtrl)) warnVisible=$warnVisible warnInside=$warnInside hintFound=$(($null -ne $hintCtrl)) hintVisible=$hintVisible") `
        -Detail ("warnRect=" + $(if ($warnCtrl) { "$($warnCtrl.Left),$($warnCtrl.Top),$($warnCtrl.Right),$($warnCtrl.Bottom)" } else { '' }) +
                 " hintRect=" + $(if ($hintCtrl) { "$($hintCtrl.Left),$($hintCtrl.Top),$($hintCtrl.Right),$($hintCtrl.Bottom)" } else { '' }))

    # --- T-10-05: 値を変更して保存 → 確認ダイアログ ---
    $setOk = $true
    try {
        [TraySettingsNative]::SetText((Get-ControlById -Controls $c1 -Id 101).Hwnd, $REMOTE_ENDPOINT)
        [TraySettingsNative]::SetComboIndex($c103.Hwnd, 1)
        [TraySettingsNative]::SetText((Get-ControlById -Controls $c1 -Id 104).Hwnd, $DUMMY_API_KEY)
        [TraySettingsNative]::SetCheck($c105.Hwnd, $true)
        [TraySettingsNative]::SetText((Get-ControlById -Controls $c1 -Id 102).Hwnd, $DUMMY_MODEL)
        [TraySettingsNative]::SetText((Get-ControlById -Controls $c1 -Id 106).Hwnd, 'C:\dummy\llama-server.exe')
        [TraySettingsNative]::SetText((Get-ControlById -Controls $c1 -Id 107).Hwnd, 'C:\dummy\model.gguf')
        [TraySettingsNative]::SetText((Get-ControlById -Controls $c1 -Id 108).Hwnd, 'https://downloads.example.invalid/model.gguf')
        [TraySettingsNative]::SetText((Get-ControlById -Controls $c1 -Id 109).Hwnd, '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef')
        [TraySettingsNative]::SetText((Get-ControlById -Controls $c1 -Id 110).Hwnd, '18080')
        [TraySettingsNative]::SetText((Get-ControlById -Controls $c1 -Id 111).Hwnd, '--ctx-size 512 -ngl 99')
        [TraySettingsNative]::SetCheck($c112.Hwnd, $false)
        [TraySettingsNative]::SetComboIndex($c113.Hwnd, 1)
        Start-Sleep -Milliseconds 200
    } catch { $setOk = $false; Diag ("set controls failed: " + $_) }
    $filled101 = Get-ChildTextById -Controls (Get-Controls -Hwnd $h1) -Id 101
    $filled104 = Get-ChildTextById -Controls (Get-Controls -Hwnd $h1) -Id 104
    $filled107 = Get-ChildTextById -Controls (Get-Controls -Hwnd $h1) -Id 107
    Save-Screenshot -Name 't10-settings-filled.png'
    Diag ("filled readback: 101=[$filled101] 104=[$filled104] 107=[$filled107]")

    [void][TraySettingsNative]::PostCommand($h1, 201)
    $mb = [IntPtr]::Zero
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt 8000) {
        $mb = [TraySettingsNative]::FindTopWindow([uint32]$p1.Proc.Id, '#32770', '')
        if ($mb -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    $mbFound = ($mb -ne [IntPtr]::Zero)
    $mbTitle = ''; $mbText = ''; $mbButtons = @()
    if ($mbFound) {
        $mbChildren = Wait-DialogControls -Hwnd $mb
        $mbTitle = [TraySettingsNative]::TitleOf($mb)
        $staticTexts = @()
        foreach ($mc in $mbChildren) {
            if ($mc.Class -eq 'Static') { $staticTexts += [string]$mc.Text }
            if ($mc.Class -eq 'Button') { $mbButtons += [string]$mc.Text }
        }
        $mbText = ($staticTexts -join "`n")
        Diag ("messagebox title=[$mbTitle] text=[" + ($mbText -replace "`r?`n", ' / ') + "] buttons=[" + ($mbButtons -join ',') + "]")
        Save-Screenshot -Name 't10-saved-messagebox.png'
    } else {
        Diag 'save messagebox not found'
    }
    $mbHasPath = $mbText.Contains($script:DefaultConfigPath)
    $mbHasWarn = $mbText.Contains('外部サーバーへ送信されます') -or $mbText.Contains('注意: リモートエンドポイント')
    $mbHasRestart = $mbText.Contains('再起動')
    Add-Check -Id 'T-10-05' -Case '値を変更して保存 → 確認ダイアログに保存先・リモート送信注意・再起動案内が出る' `
        -Pass ($setOk -and $mbFound -and ($mbTitle -eq 'Tsuzuri 設定') -and $mbHasPath -and $mbHasWarn -and $mbHasRestart) `
        -Expected 'MessageBox「Tsuzuri 設定」に保存先パス・外部送信注意・再起動案内' `
        -Actual ("setOk=$setOk mbFound=$mbFound title=[$mbTitle] hasPath=$mbHasPath hasWarn=$mbHasWarn hasRestart=$mbHasRestart") `
        -Detail ("messageboxText=[" + ($mbText -replace "`r?`n", ' / ') + "] buttons=[" + ($mbButtons -join ',') + "]")

    # メッセージボックスを OK で閉じる
    if ($mbFound) {
        $okBtn = $null
        foreach ($mc in (Get-Controls -Hwnd $mb)) { if ($mc.Class -eq 'Button') { $okBtn = $mc; break } }
        if ($null -ne $okBtn) { [void][TraySettingsNative]::PostClick($okBtn.Hwnd) }
        else { [void][TraySettingsNative]::PostCommand($mb, 1) }
    }
    $exited1 = Wait-ProcExit -Entry $p1 -TimeoutMs 10000
    if (-not $exited1) { $script:LifecycleOk = $false }
    $exit1 = if ($exited1) { $p1.Proc.ExitCode } else { -1 }
    if (-not $exited1) { Stop-TestProcess -Entry $p1 }
    Add-Check -Id 'T-10-06' -Case '保存後に設定プロセスが正常終了する（exit 0・ハングなし）' `
        -Pass ($mbFound -and $exited1 -and ($exit1 -eq 0)) `
        -Expected '保存→OK で exit 0' `
        -Actual ("exited=$exited1 exitCode=$exit1")
} else {
    Add-Case -Id 'T-10-03' -Case '未設定時は全入力欄が空・既定値の埋め込みなし（sidecar OFF / learning ON / combo 0,0）' -Status 'FAIL' -Actual 'window not open'
    Add-Case -Id 'T-10-04' -Case 'リモート設定時の外部送信注意と推奨例ラベルが画面に表示されている（固定の既定値は欄に埋め込まない）' -Status 'FAIL' -Actual 'window not open'
    Add-Case -Id 'T-10-05' -Case '値を変更して保存 → 確認ダイアログに保存先・リモート送信注意・再起動案内が出る' -Status 'FAIL' -Actual 'window not open'
    Add-Case -Id 'T-10-06' -Case '保存後に設定プロセスが正常終了する（exit 0・ハングなし）' -Status 'FAIL' -Actual 'window not open'
    if ($open1) { Stop-TestProcess -Entry $p1 }
}

# --- T-10-07: 保存内容が %APPDATA%\tsuzuri\tsuzuri.toml に反映 ---
$tomlExists = Test-Path -LiteralPath $script:DefaultConfigPath
$tm = Read-TomlFlat -Path $script:DefaultConfigPath
$shaAfterSave = Get-FileSha -Path $script:DefaultConfigPath
$tEndpoint = Get-TomlStr $tm 'engine.endpoint'
$tModel = Get-TomlStr $tm 'engine.model'
$tPrompt = Get-TomlStr $tm 'engine.prompt_format'
$tApiKey = Get-TomlStr $tm 'engine.api_key'
$tSidecarEn = Get-TomlStr $tm 'sidecar.enabled'
$tSideBin = Get-TomlStr $tm 'sidecar.binary_path'
$tSideModel = Get-TomlStr $tm 'sidecar.model_path'
$tSideUrl = Get-TomlStr $tm 'sidecar.model_download_url'
$tSideSha = Get-TomlStr $tm 'sidecar.model_sha256'
$tSidePort = Get-TomlStr $tm 'sidecar.port'
$tSideArgs = (Get-TomlArray $tm 'sidecar.extra_args') -join ' '
$tEnter = Get-TomlStr $tm 'input.enter_behavior'
$tLearn = Get-TomlStr $tm 'learning.enabled'
$tTimeout = Get-TomlStr $tm 'engine.timeout_ms'
$tMaxCand = Get-TomlStr $tm 'input.max_candidates'

$tomlChecks = @(
    @{ n = 'engine.endpoint'; ok = ($tEndpoint -eq $REMOTE_ENDPOINT); v = $tEndpoint },
    @{ n = 'engine.model'; ok = ($tModel -eq $DUMMY_MODEL); v = $tModel },
    @{ n = 'engine.prompt_format'; ok = ($tPrompt -eq 'jinen_zenz'); v = $tPrompt },
    @{ n = 'engine.api_key'; ok = ($tApiKey -eq $DUMMY_API_KEY); v = $(if ($tApiKey -eq $DUMMY_API_KEY) { $DUMMY_API_KEY } else { $tApiKey }) },
    @{ n = 'sidecar.enabled'; ok = ($tSidecarEn -eq 'true'); v = $tSidecarEn },
    @{ n = 'sidecar.binary_path'; ok = ($tSideBin -eq 'C:\dummy\llama-server.exe'); v = $tSideBin },
    @{ n = 'sidecar.model_path'; ok = ($tSideModel -eq 'C:\dummy\model.gguf'); v = $tSideModel },
    @{ n = 'sidecar.model_download_url'; ok = ($tSideUrl -eq 'https://downloads.example.invalid/model.gguf'); v = $tSideUrl },
    @{ n = 'sidecar.model_sha256'; ok = ($tSideSha -eq '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'); v = $tSideSha },
    @{ n = 'sidecar.port'; ok = ($tSidePort -eq '18080'); v = $tSidePort },
    @{ n = 'sidecar.extra_args'; ok = ($tSideArgs -eq '--ctx-size 512 -ngl 99'); v = $tSideArgs },
    @{ n = 'input.enter_behavior'; ok = ($tEnter -eq 'commit_hiragana'); v = $tEnter },
    @{ n = 'learning.enabled'; ok = ($tLearn -eq 'false'); v = $tLearn },
    @{ n = 'engine.timeout_ms(preserved)'; ok = ($tTimeout -eq '5000'); v = $tTimeout },
    @{ n = 'input.max_candidates(preserved)'; ok = ($tMaxCand -eq '5'); v = $tMaxCand }
)
$badToml = @($tomlChecks | Where-Object { -not $_.ok } | ForEach-Object { $_.n + '=' + $_.v })
Add-Check -Id 'T-10-07' -Case '保存内容が %APPDATA%\tsuzuri\tsuzuri.toml に反映される（全項目・未変更項目は保持）' `
    -Pass ($tomlExists -and $badToml.Count -eq 0) `
    -Expected 'リモート URL / モデル / jinen_zenz / ダミー API キー / sidecar 全項目 / commit_hiragana / learning=false、timeout=5000・max_candidates=5 保持' `
    -Actual ("exists=$tomlExists bad=[" + ($badToml -join ' ; ') + "]") `
    -Detail ("sha256=" + $shaAfterSave)

# --- T-10-08: 再起動（--settings 再実行）で保存値が読み込まれる ---
$p2 = $null; $h2 = [IntPtr]::Zero; $reloadedOk = $false; $reloadActual = 'not-run'
$roundtripOk = $false
if ($tomlExists) {
    $p2 = Start-TestProcess -Tag 't10-settings-reload' -ArgList @('--settings')
    $h2 = Wait-TopWindow -ProcId $p2.Proc.Id -ClassName 'TsuzuriSettingsWindowClass' -TimeoutMs 10000
    if ($h2 -ne [IntPtr]::Zero) {
        $c2 = Wait-SettingsControls -Hwnd $h2
        $r101 = Get-ChildTextById -Controls $c2 -Id 101
        $r102 = Get-ChildTextById -Controls $c2 -Id 102
        $r103 = Get-ControlById -Controls $c2 -Id 103
        $r104c = Get-ControlById -Controls $c2 -Id 104
        $r105 = Get-ControlById -Controls $c2 -Id 105
        $r106 = Get-ChildTextById -Controls $c2 -Id 106
        $r107 = Get-ChildTextById -Controls $c2 -Id 107
        $r108 = Get-ChildTextById -Controls $c2 -Id 108
        $r109 = Get-ChildTextById -Controls $c2 -Id 109
        $r110 = Get-ChildTextById -Controls $c2 -Id 110
        $r111 = Get-ChildTextById -Controls $c2 -Id 111
        $r112 = Get-ControlById -Controls $c2 -Id 112
        $r113 = Get-ControlById -Controls $c2 -Id 113
        $pwdChar = if ($null -ne $r104c) { [TraySettingsNative]::GetPasswordChar($r104c.Hwnd) } else { 0 }
        $pwdMasked = if ($null -ne $r104c) { [TraySettingsNative]::HasPasswordStyle($r104c.Hwnd) } else { $false }
        $reloadMismatch = @()
        if ($r101 -ne $REMOTE_ENDPOINT) { $reloadMismatch += "101=[$r101]" }
        if ($r102 -ne $DUMMY_MODEL) { $reloadMismatch += "102=[$r102]" }
        if ($null -eq $r103 -or [int]$r103.ComboIndex -ne 1) { $reloadMismatch += "103=[$(if ($r103) { $r103.ComboIndex } else { 'missing' })]" }
        if (-not $pwdMasked) { $reloadMismatch += '104=not-masked' }
        if ($null -eq $r105 -or [int]$r105.Check -ne 1) { $reloadMismatch += "105=[$(if ($r105) { $r105.Check } else { 'missing' })]" }
        if ($r106 -ne 'C:\dummy\llama-server.exe') { $reloadMismatch += "106=[$r106]" }
        if ($r107 -ne 'C:\dummy\model.gguf') { $reloadMismatch += "107=[$r107]" }
        if ($r108 -ne 'https://downloads.example.invalid/model.gguf') { $reloadMismatch += "108=[$r108]" }
        if ($r109 -ne '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef') { $reloadMismatch += "109=[$r109]" }
        if ($r110 -ne '18080') { $reloadMismatch += "110=[$r110]" }
        if ($r111 -ne '--ctx-size 512 -ngl 99') { $reloadMismatch += "111=[$r111]" }
        if ($null -eq $r112 -or [int]$r112.Check -ne 0) { $reloadMismatch += "112=[$(if ($r112) { $r112.Check } else { 'missing' })]" }
        if ($null -eq $r113 -or [int]$r113.ComboIndex -ne 1) { $reloadMismatch += "113=[$(if ($r113) { $r113.ComboIndex } else { 'missing' })]" }
        $reloadedOk = ($reloadMismatch.Count -eq 0)
        $reloadActual = ("mismatch=[" + ($reloadMismatch -join ' ; ') + "] maskedStyle=$pwdMasked pwdChar=0x" + ('{0:X}' -f $pwdChar))
        Save-Screenshot -Name 't10-settings-reloaded.png'
        # 無編集のまま保存し直す（API キーが読み込まれていなければ保存で消えるため、ラウンドトリップで保持を確認する）
        [void][TraySettingsNative]::PostCommand($h2, 201)
        $mb2 = [IntPtr]::Zero
        $sw2 = [System.Diagnostics.Stopwatch]::StartNew()
        while ($sw2.ElapsedMilliseconds -lt 6000) {
            $mb2 = [TraySettingsNative]::FindTopWindow([uint32]$p2.Proc.Id, '#32770', '')
            if ($mb2 -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 100
        }
        $mb2Found = ($mb2 -ne [IntPtr]::Zero)
        if ($mb2Found) {
            $mb2c = Wait-DialogControls -Hwnd $mb2
            $ok2 = $null
            foreach ($mc in $mb2c) { if ($mc.Class -eq 'Button') { $ok2 = $mc; break } }
            if ($null -ne $ok2) { [void][TraySettingsNative]::PostClick($ok2.Hwnd) }
            else { [void][TraySettingsNative]::PostCommand($mb2, 1) }
        }
        $exited2 = Wait-ProcExit -Entry $p2 -TimeoutMs 8000
        $exit2 = if ($exited2) { $p2.Proc.ExitCode } else { -1 }
        if (-not $exited2) { $script:LifecycleOk = $false; Stop-TestProcess -Entry $p2 }
        $tmAfter = Read-TomlFlat -Path $script:DefaultConfigPath
        $rtApi = Get-TomlStr $tmAfter 'engine.api_key'
        $rtEndpoint = Get-TomlStr $tmAfter 'engine.endpoint'
        $rtArgs = (Get-TomlArray $tmAfter 'sidecar.extra_args') -join ' '
        $roundtripOk = ($mb2Found -and $exited2 -and ($exit2 -eq 0) -and ($rtApi -eq $DUMMY_API_KEY) -and ($rtEndpoint -eq $REMOTE_ENDPOINT) -and ($rtArgs -eq '--ctx-size 512 -ngl 99'))
        $reloadActual += " | resave: mb=$mb2Found exit=$exit2 apiKeyKept=$($rtApi -eq $DUMMY_API_KEY) endpointKept=$($rtEndpoint -eq $REMOTE_ENDPOINT) argsKept=$($rtArgs -eq '--ctx-size 512 -ngl 99')"
    } else {
        $script:LifecycleOk = $false
        $reloadActual = 'window not open'
        Stop-TestProcess -Entry $p2
    }
} else {
    $reloadActual = 'config not saved'
}
Add-Check -Id 'T-10-08' -Case '--settings の再起動で保存値が読み込まれる（非秘密項目の表示・API キーはマスク表示、無編集で保存し直しても保持）' `
    -Pass ($reloadedOk -and $roundtripOk) `
    -Expected '前回保存した全非秘密項目が表示、104 は ES_PASSWORD（EM_GETPASSWORDCHAR≠0）、再保存で API キー等が保持' `
    -Actual $reloadActual

# --- T-10-09: 設定画面をキャンセルで閉じるとファイルは変更されない ---
$p4 = Start-TestProcess -Tag 't10-settings-cancel' -ArgList @('--settings')
$h4 = Wait-TopWindow -ProcId $p4.Proc.Id -ClassName 'TsuzuriSettingsWindowClass' -TimeoutMs 10000
$cancelOk = $false; $cancelActual = 'window not open'
if ($h4 -ne [IntPtr]::Zero) {
    [void](Wait-SettingsControls -Hwnd $h4)
    $shaBeforeCancel = Get-FileSha -Path $script:DefaultConfigPath
    [void][TraySettingsNative]::PostCommand($h4, 202)
    $exited4 = Wait-ProcExit -Entry $p4 -TimeoutMs 8000
    $exit4 = if ($exited4) { $p4.Proc.ExitCode } else { -1 }
    if (-not $exited4) { $script:LifecycleOk = $false; Stop-TestProcess -Entry $p4 }
    $shaAfterCancel = Get-FileSha -Path $script:DefaultConfigPath
    $cancelOk = ($exited4 -and ($exit4 -eq 0) -and ($shaAfterCancel -eq $shaBeforeCancel))
    $cancelActual = "exit=$exit4 fileUnchanged=$($shaAfterCancel -eq $shaBeforeCancel)"
} else {
    $script:LifecycleOk = $false
    Stop-TestProcess -Entry $p4
}
Add-Check -Id 'T-10-09' -Case '設定画面をキャンセルで閉じると exit 0 で、設定ファイルは変更されない' `
    -Pass $cancelOk `
    -Expected 'キャンセルで exit 0、tsuzuri.toml のハッシュ不変' `
    -Actual $cancelActual

# ===========================================================================
# パート B: 常駐モードのトレイ常駐とトレイ経由の設定画面
# ===========================================================================
[System.IO.File]::WriteAllText($script:TrayConfigPath, "[learning]`r`nenabled = false`r`n", (New-Object System.Text.UTF8Encoding($false)))
$trayConfigSha = Get-FileSha -Path $script:TrayConfigPath

$p3 = Start-TestProcess -Tag 't10-tray-resident' -ArgList @('--config', $script:TrayConfigPath)
$hTray = Wait-TopWindow -ProcId $p3.Proc.Id -ClassName 'TsuzuriTrayHostClass' -TimeoutMs 10000
$trayOpen = ($hTray -ne [IntPtr]::Zero)
if (-not $trayOpen) { $script:LifecycleOk = $false }
$trayTitle = ''; $trayVis = $false; $trayWin = $null
if ($trayOpen) {
    $trayWin = [TraySettingsNative]::TopWindows([uint32]$p3.Proc.Id) | Where-Object { $_.Hwnd -eq $hTray } | Select-Object -First 1
    if ($trayWin) { $trayTitle = $trayWin.Title; $trayVis = $trayWin.Visible }
}
$procAlive = (-not $p3.Proc.HasExited)
Add-Check -Id 'T-10-10' -Case '常駐起動でトレイホストウィンドウ（TsuzuriTrayHostClass）が生成され、プロセスが生存する' `
    -Pass ($trayOpen -and ($trayTitle -eq 'Tsuzuri Tray Host') -and $procAlive) `
    -Expected '非表示トップレベルウィンドウ TsuzuriTrayHostClass / タイトル Tsuzuri Tray Host / プロセス生存' `
    -Actual ("open=$trayOpen title=[$trayTitle] visible=$trayVis alive=$procAlive pid=$($p3.Proc.Id) hiddenHostOK=$(-not $trayVis)")

# --- T-10-11: トレイアイコンのシェル登録 ---
$iconInfo = if ($trayOpen) { [TraySettingsNative]::TrayIconInfo($hTray, [uint32]1) } else { 'no tray window' }
$iconHrOk = ($iconInfo -match '^hr=0x00000000\|rect=(-?\d+),(-?\d+),(-?\d+),(-?\d+)$')
$iconRectOk = $false; $iconRectText = ''
if ($iconHrOk) {
    $il = [int]$Matches[1]; $it = [int]$Matches[2]; $ir = [int]$Matches[3]; $ib = [int]$Matches[4]
    $iconRectText = "$il,$it,$ir,$ib"
    $scr = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $iconRectOk = ($ir -gt $il -and $ib -gt $it -and $il -ge 0 -and $it -ge 0 -and $ir -le $scr.Width -and $ib -le $scr.Height)
    Save-Screenshot -Name 't10-tray-desktop.png'
    $cx = [Math]::Max(0, $il - 30); $cy = [Math]::Max(0, $it - 30)
    $cw = [Math]::Min($scr.Width - $cx, ($ir - $il) + 60); $ch = [Math]::Min($scr.Height - $cy, ($ib - $it) + 60)
    if ($cw -gt 0 -and $ch -gt 0) { Save-Crop -Name 't10-tray-icon-area.png' -X $cx -Y $cy -W $cw -H $ch }
}
Add-Check -Id 'T-10-11' -Case 'トレイアイコンがシェルに登録されている（Shell_NotifyIconGetRect が S_OK・画面内の矩形）' `
    -Pass ($trayOpen -and $iconHrOk -and $iconRectOk) `
    -Expected 'Shell_NotifyIconGetRect = S_OK(0) で画面内の 1x1 以上の矩形' `
    -Actual ("info=[$iconInfo] hrOk=$iconHrOk rectOk=$iconRectOk")

# --- T-10-19: トレイアイコンのツールチップ文字列（ベストエフォート。OS API で取得できなければ SKIP） ---
$tipFound = $false; $tipText = ''; $tipDiag = ''
if ($trayOpen -and ($iconInfo -match '^hr=0x00000000\|rect=(-?\d+),(-?\d+),(-?\d+),(-?\d+)$')) {
    $tl = [int]$Matches[1]; $tt = [int]$Matches[2]; $tr = [int]$Matches[3]; $tb = [int]$Matches[4]
    $tcx = [int](($tl + $tr) / 2); $tcy = [int](($tt + $tb) / 2)
    [void][TraySettingsNative]::SetCursorPos($tcx, $tcy)
    Start-Sleep -Milliseconds 1800
    $allWins = [TraySettingsNative]::TopWindows(0)
    foreach ($w in $allWins) {
        if ($w.Class -eq 'tooltips_class32' -and $w.Visible -and $w.Title -match [regex]::Escape("Tsuzuri v$($script:AppVersion)")) { $tipFound = $true; $tipText = $w.Title }
    }
    $tipDiag = "cursor=($tcx,$tcy) found=$tipFound text=[$tipText]"
    [void][TraySettingsNative]::SetCursorPos(10, 10)
    Start-Sleep -Milliseconds 200
} else { $tipDiag = "icon info not parsed: $iconInfo" }
if ($tipFound) {
    $tipExpected = "Tsuzuri v$($script:AppVersion) 日本語入力（右クリックで設定・更新・切替・終了）"
    Add-Check -Id 'T-10-19' -Case ("トレイアイコンのツールチップにバージョンが含まれる（ホバーで tooltips_class32 から取得）") `
        -Pass ($tipText -eq $tipExpected) -Expected $tipExpected -Actual ("tooltip=[" + $tipText + "]")
} else {
    Add-Case -Id 'T-10-19' -Case 'トレイアイコンのツールチップ文字列' -Status 'SKIP' -Detail ("OS API で取得できず（ホバー試行: " + $tipDiag + "）。文字列は settings_model.rs の単体試験で検証。")
}

# --- T-10-12: トレイメニューの表示と項目 ---
$menuWin1 = $null; $menuItems1 = @{}; $menuOk1 = $false; $menuClose1 = $false; $menuDiag = ''
if ($trayOpen) {
    $menuWin1 = Open-TrayMenu -TrayHwnd $hTray -ProcId $p3.Proc.Id -TimeoutMs 6000
    if ($null -ne $menuWin1) {
        Start-Sleep -Milliseconds 700
        $rawItems1 = [TraySettingsNative]::MenuItems($menuWin1.Hwnd)
        $menuDiag = ($rawItems1 -join ' ;; ')
        $menuItems1 = Get-MenuItemMap -MenuWin $menuWin1
        Save-Screenshot -Name 't10-tray-menu.png'
        $itemOk = ($menuItems1.ContainsKey(1001) -and ([string]$menuItems1[1001]) -eq '日本語入力を無効化（現在: あ）') -and
                  ($menuItems1.ContainsKey(1002) -and ([string]$menuItems1[1002]) -eq '設定を開く...') -and
                  ($menuItems1.ContainsKey(1004) -and ([string]$menuItems1[1004]) -eq '終了')
        $verItemOk = $false; $verItemText = ''
        foreach ($line in $rawItems1) {
            if ($line -match '^\d+\|id=1000\|state=0x[0-9A-Fa-f]+\|grayed=True\|text=(.*)$') {
                $verItemText = $Matches[1]
                $verItemOk = ($verItemText -eq ("Tsuzuri v" + $script:AppVersion))
            }
        }
        $sepOk = $false
        foreach ($line in $rawItems1) { if ($line -match '\|id=0\|') { $sepOk = $true } }
        $menuOk1 = ($itemOk -and $sepOk -and $verItemOk)
        $menuClose1 = Close-TrayMenu -TrayHwnd $hTray -ProcId $p3.Proc.Id
        if (-not $menuClose1) { $script:LifecycleOk = $false }
    } else {
        $menuDiag = 'menu window #32768 not found'
        if ($null -ne (Get-TrayMenuWindow -ProcId $p3.Proc.Id)) { $menuClose1 = Close-TrayMenu -TrayHwnd $hTray -ProcId $p3.Proc.Id }
    }
}
Add-Check -Id 'T-10-12' -Case ("トレイの右クリックでメニューが表示され、先頭に無効なバージョン項目（id=1000 grayed=True / Tsuzuri v$($script:AppVersion)）と区切り、既存項目（モード切替・設定を開く・終了）が正しく、閉じられる") `
    -Pass ($trayOpen -and $menuOk1 -and $menuClose1) `
    -Expected ("id=1000 grayed=True「Tsuzuri v$($script:AppVersion)」/ 1001「日本語入力を無効化（現在: あ）」/ 1002「設定を開く...」/ 1004「終了」/ separator、Escape で消える") `
    -Actual ("menuFound=$(($null -ne $menuWin1)) itemsOk=$itemOk verItemOk=$verItemOk sepOk=$sepOk closed=$menuClose1 verItem=[$verItemText]") `
    -Detail $menuDiag

# --- T-10-13: モード切替（あ↔DIRECT）がメニュー表示に反映 ---
$toggleOk = $false; $toggleActual = 'not-run'; $toggleDetail = ''; $closeA = $false; $closeB = $false
if ($trayOpen -and $menuClose1) {
    [void][TraySettingsNative]::PostCommand($hTray, 1001)
    Start-Sleep -Milliseconds 500
    $menuA = Open-TrayMenu -TrayHwnd $hTray -ProcId $p3.Proc.Id -TimeoutMs 5000
    $labelA = ''; $itemsA = @{}
    if ($null -ne $menuA) {
        Start-Sleep -Milliseconds 200
        $itemsA = Get-MenuItemMap -MenuWin $menuA
        if ($itemsA.ContainsKey(1001)) { $labelA = [string]$itemsA[1001] }
        $closeA = Close-TrayMenu -TrayHwnd $hTray -ProcId $p3.Proc.Id
    }
    [void][TraySettingsNative]::PostCommand($hTray, 1001)
    Start-Sleep -Milliseconds 500
    $menuB = Open-TrayMenu -TrayHwnd $hTray -ProcId $p3.Proc.Id -TimeoutMs 5000
    $labelB = ''; $itemsB = @{}
    if ($null -ne $menuB) {
        Start-Sleep -Milliseconds 200
        $itemsB = Get-MenuItemMap -MenuWin $menuB
        if ($itemsB.ContainsKey(1001)) { $labelB = [string]$itemsB[1001] }
        $closeB = Close-TrayMenu -TrayHwnd $hTray -ProcId $p3.Proc.Id
    }
    $toggleOk = ($labelA -eq '日本語入力を有効化（現在: DIRECT）') -and ($labelB -eq '日本語入力を無効化（現在: あ）') -and $closeA -and $closeB
    $toggleActual = "afterToggle1=[$labelA] afterToggle2=[$labelB] closedA=$closeA closedB=$closeB"
    $toggleDetail = ("menuA=" + (($itemsA.Values) -join ' / ') + " ;; menuB=" + (($itemsB.Values) -join ' / '))
}
Add-Check -Id 'T-10-13' -Case 'トレイ経由のモード切替（WM_COMMAND 1001）でメニュー表示が あ→DIRECT→あ と変わる' `
    -Pass $toggleOk `
    -Expected '1 回目切替後「日本語入力を有効化（現在: DIRECT）」、2 回目で「無効化（現在: あ）」に戻る' `
    -Actual $toggleActual `
    -Detail $toggleDetail

# --- T-10-14: トレイから設定画面を開く ---
$traySettingsOpen = $false; $traySettingsOk = $false; $traySettingsActual = 'not-run'; $afterOk = $false
if ($trayOpen) {
    [void][TraySettingsNative]::PostCommand($hTray, 1002)
    $hSet = Wait-TopWindow -ProcId $p3.Proc.Id -ClassName 'TsuzuriSettingsWindowClass' -TimeoutMs 6000
    if ($hSet -ne [IntPtr]::Zero) {
        $traySettingsOpen = $true
        Start-Sleep -Milliseconds 250
        $setWin = [TraySettingsNative]::TopWindows([uint32]$p3.Proc.Id) | Where-Object { $_.Hwnd -eq $hSet } | Select-Object -First 1
        $cSet = Wait-SettingsControls -Hwnd $hSet
        $labelsSet = Get-LabelTexts -Controls $cSet
        $savePathLabel = ('保存先: ' + $script:TrayConfigPath)
        $hasPath = ($labelsSet -contains $savePathLabel)
        $edit101Set = Get-ChildTextById -Controls $cSet -Id 101
        $learn112 = Get-ControlById -Controls $cSet -Id 112
        $learnOff = ($null -ne $learn112 -and [int]$learn112.Check -eq 0)
        Save-Screenshot -Name 't10-tray-settings.png'
        Start-Sleep -Milliseconds 1200
        $stillVisible = ($null -ne $setWin -and [TraySettingsNative]::IsWindowVisible($hSet))
        $aliveDuring = (-not $p3.Proc.HasExited)
        $traySettingsOk = ($hasPath -and ($edit101Set -eq '') -and $learnOff -and $stillVisible -and $aliveDuring)
        $traySettingsActual = "savePathLabel=$hasPath endpoint=[$edit101Set] learningCheck=$(if ($learn112) { $learn112.Check } else { -1 }) stillVisibleAfter1.2s=$stillVisible alive=$aliveDuring"
        # キャンセルで閉じる
        [void][TraySettingsNative]::PostCommand($hSet, 202)
        $closed = Wait-WindowGone -Hwnd $hSet -TimeoutMs 5000
        $aliveAfter = (-not $p3.Proc.HasExited)
        $trayHostStill = [TraySettingsNative]::IsWindow($hTray)
        $shaTrayAfter = Get-FileSha -Path $script:TrayConfigPath
        $afterOk = ($closed -and $aliveAfter -and $trayHostStill -and ($shaTrayAfter -eq $trayConfigSha))
        $traySettingsActual += " | closed=$closed aliveAfter=$aliveAfter trayHostStill=$trayHostStill configUnchanged=$($shaTrayAfter -eq $trayConfigSha)"
    } else {
        $traySettingsActual = 'settings window not opened from tray'
    }
}
Add-Check -Id 'T-10-14' -Case 'トレイの「設定を開く」で同プロセスの設定画面が開き、保存先が --config の tray-test.toml・学習 OFF を反映し、1.2 秒後も可視のまま' `
    -Pass ($trayOpen -and $traySettingsOk) `
    -Expected 'TsuzuriSettingsWindowClass が同 PID に出現、保存先表示が tray-test.toml、学習チェック OFF、UI 消失なし' `
    -Actual $traySettingsActual
if (-not $traySettingsOk -and $traySettingsOpen) { $script:LifecycleOk = $false }
Add-Check -Id 'T-10-15' -Case 'トレイから開いた設定画面をキャンセルで閉じても常駐プロセスとトレイは生存し、設定ファイルは不変' `
    -Pass ($trayOpen -and $traySettingsOpen -and $afterOk) `
    -Expected 'キャンセルで閉じる / プロセス生存 / トレイホスト生存 / tray-test.toml のハッシュ不変' `
    -Actual $(if ($traySettingsOpen) { $traySettingsActual } else { 'settings window not opened' })

# --- T-10-16: トレイの終了コマンドで正常終了・残留なし ---
$exitOk = $false; $exitActual = 'not-run'
if ($trayOpen -and (-not $p3.Proc.HasExited)) {
    [void][TraySettingsNative]::PostCommand($hTray, 1004)
    $exited3 = Wait-ProcExit -Entry $p3 -TimeoutMs 10000
    $exit3 = if ($exited3) { $p3.Proc.ExitCode } else { -1 }
    if (-not $exited3) { $script:LifecycleOk = $false; Stop-TestProcess -Entry $p3 }
    $winGone = -not [TraySettingsNative]::IsWindow($hTray)
    $iconAfter = [TraySettingsNative]::TrayIconInfo($hTray, [uint32]1)
    $iconGone = ($iconAfter -notmatch '^hr=0x00000000')
    $procGone = $false
    for ($k = 0; $k -lt 30; $k++) {
        try { $still = Get-Process -Id $p3.Proc.Id -ErrorAction Stop } catch { $procGone = $true; break }
        Start-Sleep -Milliseconds 100
    }
    $exitOk = ($exited3 -and ($exit3 -eq 0) -and $winGone -and $iconGone -and $procGone)
    $exitActual = "exited=$exited3 exitCode=$exit3 hostWindowGone=$winGone iconInfoAfter=[$iconAfter] procGone=$procGone"
    Save-Screenshot -Name 't10-after-exit.png'
} else {
    if ($trayOpen) { Stop-TestProcess -Entry $p3 }
    $exitActual = 'resident process was not alive before exit test'
}
Add-Check -Id 'T-10-16' -Case 'トレイの「終了」でプロセスが exit 0 で終了し、ウィンドウ・トレイアイコン・プロセスが残らない' `
    -Pass $exitOk `
    -Expected 'exit 0 / IsWindow=false / Shell_NotifyIconGetRect が失敗（解除）/ プロセス消失' `
    -Actual $exitActual

# --- T-10-17: ライフサイクル総括（起動失敗・UI 消失なし） ---
$allExited = $true
foreach ($entry in $script:Procs) {
    if (-not $entry.Proc.HasExited) { $allExited = $false }
}
$lifecycleOk = ($script:LifecycleOk -and $allExited -and $open1 -and $trayOpen -and $menuClose1)
Add-Check -Id 'T-10-17' -Case '起動失敗・UI 消失・ハングなし（全ウィンドウ検出・メニュー閉鎖・全プロセス終了）' `
    -Pass $lifecycleOk `
    -Expected '全待機が時間内成功、全テストプロセスが自発終了（exit 0）' `
    -Actual ("lifecycleOk=$($script:LifecycleOk) allExited=$allExited open1=$open1 trayOpen=$trayOpen menuClosed=$menuClose1")

} finally {
    # 子プロセスの後始末
    foreach ($entry in $script:Procs) { Stop-TestProcess -Entry $entry }
    # 既定設定ファイルの復元
    try {
        if (Test-Path -LiteralPath $script:DefaultConfigPath) { Remove-Item -LiteralPath $script:DefaultConfigPath -Force -ErrorAction SilentlyContinue }
        if ($script:ConfigBackup -and (Test-Path -LiteralPath $script:ConfigBackup)) {
            $dir = Split-Path -Parent $script:DefaultConfigPath
            if ($dir -and -not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
            Copy-Item -LiteralPath $script:ConfigBackup -Destination $script:DefaultConfigPath -Force
            Remove-Item -LiteralPath $script:ConfigBackup -Force -ErrorAction SilentlyContinue
            Diag '既存の tsuzuri.toml を復元しました'
        }
    } catch { Diag ("config restore failed: " + $_) }
}

# ---------------------------------------------------------------------------
# 出力
# ---------------------------------------------------------------------------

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
    ExePath   = $script:Exe
    Commit    = $env:GITHUB_SHA
    Summary   = [pscustomobject]@{ Total = $script:Results.Count; Pass = $passCount; Fail = $failCount; Skip = $skipCount }
    Results   = $script:Results.ToArray()
}
[System.IO.File]::WriteAllText($jsonPath, ($meta | ConvertTo-Json -Depth 6), (New-Object System.Text.UTF8Encoding($false)))

$md = @()
$md += '# Tsuzuri トレイ常駐・設定画面 E2E 結果（Windows 実機 T-10）'
$md += ''
$md += "- 実行日時: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
$md += "- 環境: $($env:COMPUTERNAME) / user=$($env:USERNAME) / PowerShell $($PSVersionTable.PSVersion)"
$md += "- EXE: $($script:Exe) / commit: $($env:GITHUB_SHA)"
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
Write-Host ("T-10 E2E: {0} 件中 PASS {1} / FAIL {2} / SKIP {3}" -f $script:Results.Count, $passCount, $failCount, $skipCount)
Write-Host ("report: " + $reportPath)
if ($failCount -gt 0) { exit 1 } else { exit 0 }
