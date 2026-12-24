<#
.SYNOPSIS
  Tsuzuri（つづり）高速入力のキー取りこぼし試験ハーネス（Windows 用）。

.DESCRIPTION
  ローマ字 200 文字を指定速度で SendInput で送り（既定は仮想キー、`-SendMode unicode` も可）、
  受け側（テスト用エディタ／メモ帳／VSCode／ブラウザ）から読み戻して差分を取る。
  判定は docs/TESTS.md 2.3、切り分けは 2.6 に従う。

  Tsuzuri 側は試験用の注入受理モードで起動しておく（既定 OFF）:
    tsuzuri-win.exe --test-accept-injected --test-trace-log .\tsuzuri-trace.jsonl

  使い方の例:
    # まず Windows 非依存の自己試験（どこでも動く）
    pwsh -NoProfile -File Invoke-KeyDropTest.ps1 -SelfTest

    # 実行計画だけ出す（送信しない）
    pwsh -NoProfile -File Invoke-KeyDropTest.ps1 -DryRun

    # テスト用エディタへ 25/50/100 文字/秒 × 10 反復（要 STA・対話デスクトップ）
    powershell.exe -STA -NoProfile -File Invoke-KeyDropTest.ps1 -Target self -Repeat 10 `
        -AppLog .\tsuzuri-trace.jsonl -HookPattern 'hook received keys=(\d+)'

    # メモ帳へ（ウィンドウタイトルで指定）
    powershell.exe -STA -NoProfile -File Invoke-KeyDropTest.ps1 -Target notepad -WindowTitle 'メモ帳|Notepad'

  注意:
    - Hiragana モードでは受信文字列は変換後になり、送信したローマ字と直接は比べられない。
      Direct モード（Ctrl+Space で手動切替、-ImeMode direct）なら文字列をそのまま比較できる。
      Hiragana では -ExpectedFile に変換後の期待文字列を渡すか、-AppLog のトレースと突合する。
    - 実行前に妥当性ゲートで「注入が処理されているか」を確かめ、満たさなければ exit 2 で止まる。
    - 管理者権限で動くウィンドウには UIPI で入力が届かない。非管理者で実行する。
#>

#Requires -Version 5.1
[CmdletBinding()]
param(
    [ValidateSet('self', 'notepad', 'vscode', 'browser')]
    [string]$Target = 'self',

    # 対象ウィンドウのタイトル（正規表現）。$Target が self 以外のときに使う。
    [string]$WindowTitle = '',

    [ValidateSet('fixed-dummy', 'local-llm')]
    [string]$Engine = 'fixed-dummy',

    # vk     : 通常の仮想キー＋必要なら Shift（実打鍵に近く、フックが処理する。既定）
    # unicode: KEYEVENTF_UNICODE（フックには VK_PACKET で届き translate_vk の対象外。
    #          「アプリに文字が届くか」の確認用）
    [ValidateSet('unicode', 'vk')]
    [string]$SendMode = 'vk',

    # 文字/秒。カンマ区切り（例 '25,50,100'）。0 は「間隔なしのバースト」。
    # -File で起動すると配列がそのまま文字列で来るため、自前で分解する。
    [string]$Rates = '25,50,100',

    [ValidateRange(1, 10000)][int]$Length = 200,
    [int]$Seed = 20261224,
    # コーパスに語間の空白を含める（既定は英小文字のみ 200 文字。Hiragana モードでは空白が
    # フックに飲み込まれて候補生成に乗らないため、既定は空白なし）
    [switch]$IncludeSpace,
    [ValidateRange(1, 1000)][int]$Repeat = 10,

    # 打鍵後に文字が出るのを待つ上限。LLM 変換の完了待ちに使う。
    [ValidateRange(200, 60000)][int]$SettleMs = 5000,

    # 200 文字を打ったあとに確定キーを送るか。
    # Tsuzuri は変換結果を Enter で確定してアプリへ出すため、既定で送る。
    [ValidateSet('enter', 'none')]
    [string]$CommitKey = 'enter',

    # 試験中の IME モード（記録と妥当性ゲートの期待値に使う。切替は手動）
    [ValidateSet('direct', 'hiragana')]
    [string]$ImeMode = 'hiragana',

    # 実行前に Ctrl+Space を 1 回送って IME モードを切り替える（手動切替の代わり。
    # 注入受理モードで起動しているときだけ有効）
    [switch]$ToggleIme,

    # 変換後の期待文字列（あれば送信文字列ではなくこれと比較する）
    [string]$ExpectedFile = '',

    # 「フックが注入キーを処理しているか」の事前確認を飛ばす（自己試験用の裏口）
    [switch]$SkipSmokeCheck,

    [string]$OutDir = '',

    # フック受信数をアプリログから拾うときの正規表現（数字 1 つをグループ 1 で）。
    [string]$HookPattern = '',
    [string]$AppLog = '',

    [switch]$SelfTest,
    [switch]$DryRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$script:ModulePath = Join-Path $PSScriptRoot 'KeyDrop.Diff.psm1'
Import-Module $script:ModulePath -Force

# '25,50,100' / '25 50 100' / @(25,50,100) のどれでも受ける
$rateList = New-Object System.Collections.Generic.List[int]
foreach ($piece in ($Rates -split '[,;\s]+')) {
    if (-not $piece) { continue }
    $value = 0
    if (-not [int]::TryParse($piece, [ref]$value)) {
        throw "速度の指定を解釈できません: '$piece'（例: -Rates 25,50,100）"
    }
    if ($value -lt 0) { throw "速度は 0 以上: $value" }
    $rateList.Add($value)
}
if ($rateList.Count -eq 0) { throw '速度の指定が空です（-Rates 25,50,100）' }
$rateValues = $rateList.ToArray()

# ---------------------------------------------------------------------------
# Windows API（SendInput と前景ウィンドウ操作）
# ---------------------------------------------------------------------------

$script:NativeSource = @'
using System;
using System.Runtime.InteropServices;

public class KeyDropNative
{
    public const uint INPUT_KEYBOARD = 1;
    public const uint KEYEVENTF_KEYUP = 0x0002;
    public const uint KEYEVENTF_UNICODE = 0x0004;
    public const ushort VK_CONTROL = 0x11;
    public const ushort VK_A = 0x41;
    public const ushort VK_C = 0x43;

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT
    {
        public int dx;
        public int dy;
        public uint mouseData;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT
    {
        public ushort wVk;
        public ushort wScan;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct HARDWAREINPUT
    {
        public uint uMsg;
        public ushort wParamL;
        public ushort wParamH;
    }

    [StructLayout(LayoutKind.Explicit)]
    public struct InputUnion
    {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
        [FieldOffset(0)] public HARDWAREINPUT hi;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct INPUT
    {
        public uint type;
        public InputUnion U;
    }

    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern IntPtr GetForegroundWindow();

    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll")]
    public static extern short VkKeyScan(char ch);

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
}
'@

function Initialize-KeyDropNative {
    if (-not ('KeyDropNative' -as [type])) {
        Add-Type -TypeDefinition $script:NativeSource -Language CSharp | Out-Null
    }
}

function New-UnicodeInputPair {
    param([char]$Char)
    return @(
        [KeyDropNative]::UnicodeKey($Char, $false),
        [KeyDropNative]::UnicodeKey($Char, $true)
    )
}

function Send-UnicodeBurst {
    <#
      1 文字分（KEYDOWN + KEYUP）をまとめて送る。戻り値は Sent / Accepted。
    #>
    param([char]$Char)
    $pairs = New-UnicodeInputPair -Char $Char
    $size = [System.Runtime.InteropServices.Marshal]::SizeOf([type][KeyDropNative+INPUT])
    $accepted = [KeyDropNative]::SendInput(2, [KeyDropNative+INPUT[]]$pairs, $size)
    return [pscustomobject]@{ Sent = 2; Accepted = [int]$accepted }
}

function Send-VkChar {
    <#
      通常の仮想キーとして 1 文字送る（必要なら Shift を挟む）。
      フックは KEYEVENTF_UNICODE の入力を VK_PACKET(0xE7) として受け取るため、
      「フックがキーを受けたか」を見たいときはこちらを使う。
      戻り値は Sent / Accepted。
    #>
    param([char]$Char)
    $scan = [int][KeyDropNative]::VkKeyScan($Char)
    if ($scan -lt 0) {
        # 仮想キーに割り当てが無い文字（かな等）は Unicode で送るしかない
        return (Send-UnicodeBurst -Char $Char)
    }
    $vk = [uint16]($scan -band 0xFF)
    $needsShift = ((($scan -shr 8) -band 0x01) -eq 1)
    $size = [System.Runtime.InteropServices.Marshal]::SizeOf([type][KeyDropNative+INPUT])

    if ($needsShift) {
        $inputs = @(
            [KeyDropNative]::VirtualKey([uint16]0x10, $false),   # Shift down
            [KeyDropNative]::VirtualKey($vk, $false),
            [KeyDropNative]::VirtualKey($vk, $true),
            [KeyDropNative]::VirtualKey([uint16]0x10, $true)     # Shift up
        )
        $accepted = [KeyDropNative]::SendInput(4, [KeyDropNative+INPUT[]]$inputs, $size)
        return [pscustomobject]@{ Sent = 4; Accepted = [int]$accepted }
    }

    $inputs = @(
        [KeyDropNative]::VirtualKey($vk, $false),
        [KeyDropNative]::VirtualKey($vk, $true)
    )
    $accepted = [KeyDropNative]::SendInput(2, [KeyDropNative+INPUT[]]$inputs, $size)
    return [pscustomobject]@{ Sent = 2; Accepted = [int]$accepted }
}

function Send-UnicodeAll {
    <#
      文字列全体を 1 回の SendInput で送る（バースト）。戻り値は受理された INPUT 数。
    #>
    param([string]$Text)
    $count = $Text.Length * 2
    $inputs = New-Object 'KeyDropNative+INPUT[]' $count
    $index = 0
    foreach ($ch in $Text.ToCharArray()) {
        $inputs[$index] = [KeyDropNative]::UnicodeKey($ch, $false)
        $inputs[($index + 1)] = [KeyDropNative]::UnicodeKey($ch, $true)
        $index += 2
    }
    $size = [System.Runtime.InteropServices.Marshal]::SizeOf([type][KeyDropNative+INPUT])
    $accepted = [KeyDropNative]::SendInput([uint32]$count, $inputs, $size)
    return [pscustomobject]@{ Sent = $count; Accepted = [int]$accepted }
}

function Send-ReturnKey {
    <#
      確定用の Enter（VK_RETURN = 0x0D）。戻り値は Sent / Accepted。
    #>
    $inputs = @(
        [KeyDropNative]::VirtualKey([uint16]0x0D, $false),
        [KeyDropNative]::VirtualKey([uint16]0x0D, $true)
    )
    $size = [System.Runtime.InteropServices.Marshal]::SizeOf([type][KeyDropNative+INPUT])
    $accepted = [KeyDropNative]::SendInput(2, [KeyDropNative+INPUT[]]$inputs, $size)
    return [pscustomobject]@{ Sent = 2; Accepted = [int]$accepted }
}

function Send-VkAll {
    <#
      文字列全体を 1 回の SendInput で仮想キーとして送る（バースト用）。
      戻り値は Sent / Accepted。
    #>
    param([string]$Text)
    $list = New-Object System.Collections.Generic.List[object]
    foreach ($ch in $Text.ToCharArray()) {
        $scan = [int][KeyDropNative]::VkKeyScan($ch)
        if ($scan -lt 0) {
            $list.Add([KeyDropNative]::UnicodeKey($ch, $false))
            $list.Add([KeyDropNative]::UnicodeKey($ch, $true))
            continue
        }
        $vk = [uint16]($scan -band 0xFF)
        if ((($scan -shr 8) -band 0x01) -eq 1) {
            $list.Add([KeyDropNative]::VirtualKey([uint16]0x10, $false))
            $list.Add([KeyDropNative]::VirtualKey($vk, $false))
            $list.Add([KeyDropNative]::VirtualKey($vk, $true))
            $list.Add([KeyDropNative]::VirtualKey([uint16]0x10, $true))
        }
        else {
            $list.Add([KeyDropNative]::VirtualKey($vk, $false))
            $list.Add([KeyDropNative]::VirtualKey($vk, $true))
        }
    }
    $arr = $list.ToArray()
    $size = [System.Runtime.InteropServices.Marshal]::SizeOf([type][KeyDropNative+INPUT])
    $accepted = [KeyDropNative]::SendInput([uint32]$arr.Length, [KeyDropNative+INPUT[]]$arr, $size)
    return [pscustomobject]@{ Sent = $arr.Length; Accepted = [int]$accepted }
}

function Send-ToggleImeChord {
    <#
      Ctrl+Space を修飾キー別送で送る（ハーネスの自動切替用）。
      注入受理モードで起動していないとフックに無視される。
    #>
    $size = [System.Runtime.InteropServices.Marshal]::SizeOf([type][KeyDropNative+INPUT])
    $ctrlDown = [KeyDropNative]::VirtualKey([KeyDropNative]::VK_CONTROL, $false)
    $ctrlUp = [KeyDropNative]::VirtualKey([KeyDropNative]::VK_CONTROL, $true)
    $spaceDown = [KeyDropNative]::VirtualKey([uint16]0x20, $false)
    $spaceUp = [KeyDropNative]::VirtualKey([uint16]0x20, $true)
    [void][KeyDropNative]::SendInput(1, [KeyDropNative+INPUT[]]@($ctrlDown), $size)
    Wait-WithPump -Milliseconds 80
    [void][KeyDropNative]::SendInput(2, [KeyDropNative+INPUT[]]@($spaceDown, $spaceUp), $size)
    Wait-WithPump -Milliseconds 80
    [void][KeyDropNative]::SendInput(1, [KeyDropNative+INPUT[]]@($ctrlUp), $size)
    Wait-WithPump -Milliseconds 150
}

function Send-CtrlKey {
    param([ushort]$Vk)
    $inputs = @(
        [KeyDropNative]::VirtualKey([KeyDropNative]::VK_CONTROL, $false),
        [KeyDropNative]::VirtualKey($Vk, $false),
        [KeyDropNative]::VirtualKey($Vk, $true),
        [KeyDropNative]::VirtualKey([KeyDropNative]::VK_CONTROL, $true)
    )
    $size = [System.Runtime.InteropServices.Marshal]::SizeOf([type][KeyDropNative+INPUT])
    return [KeyDropNative]::SendInput(4, $inputs, $size)
}

# ---------------------------------------------------------------------------
# メッセージポンプ（テスト用エディタを生かしたまま待つ）
# ---------------------------------------------------------------------------

function Invoke-MessagePump {
    param([int]$Milliseconds = 1)
    if ('System.Windows.Forms.Form' -as [type]) {
        [System.Windows.Forms.Application]::DoEvents()
    }
    if ($Milliseconds -gt 0) { Start-Sleep -Milliseconds $Milliseconds }
}

function Wait-WithPump {
    param([int]$Milliseconds)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $Milliseconds) {
        Invoke-MessagePump -Milliseconds 1
    }
}

# ---------------------------------------------------------------------------
# テスト用エディタ
# ---------------------------------------------------------------------------

function New-TestEditor {
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type -AssemblyName System.Drawing

    $form = New-Object System.Windows.Forms.Form
    $form.Text = 'Tsuzuri KeyDrop Test Editor'
    $form.Width = 900
    $form.Height = 320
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
    $form.BringToFront()
    [void]$box.Focus()
    Wait-WithPump -Milliseconds 300

    return [pscustomobject]@{ Form = $form; Box = $box }
}

# ---------------------------------------------------------------------------
# 対象ウィンドウ（メモ帳など）
# ---------------------------------------------------------------------------

function Get-TargetWindowHandle {
    param([string]$TitlePattern)
    $procs = Get-Process | Where-Object {
        $_.MainWindowHandle -ne 0 -and $_.MainWindowTitle -and $_.MainWindowTitle -match $TitlePattern
    }
    if (-not $procs) { throw "ウィンドウが見つかりません（-WindowTitle '$TitlePattern'）" }
    return ($procs | Select-Object -First 1)
}

function Focus-TargetWindow {
    param($Process)
    [void][KeyDropNative]::ShowWindow($Process.MainWindowHandle, 5)  # SW_SHOW
    [void][KeyDropNative]::SetForegroundWindow($Process.MainWindowHandle)
    Wait-WithPump -Milliseconds 400
    if ([KeyDropNative]::GetForegroundWindow() -ne $Process.MainWindowHandle) {
        throw '対象ウィンドウを前面にできません。手動でクリックしてから再実行してください。'
    }
}

function Read-TargetTextViaClipboard {
    # Ctrl+A → Ctrl+C → クリップボード
    [void][System.Windows.Forms.Clipboard]::Clear()
    [void](Send-CtrlKey -Vk ([KeyDropNative]::VK_A))
    Wait-WithPump -Milliseconds 150
    [void](Send-CtrlKey -Vk ([KeyDropNative]::VK_C))
    Wait-WithPump -Milliseconds 200
    $text = ''
    try { $text = [System.Windows.Forms.Clipboard]::GetText() } catch { $text = '' }
    return $text
}

function Clear-TargetText {
    # Ctrl+A で全選択 → Delete で消す（VK_DELETE = 0x2E）
    [void](Send-CtrlKey -Vk ([KeyDropNative]::VK_A))
    $inputs = @(
        [KeyDropNative]::VirtualKey([uint16]0x2E, $false),
        [KeyDropNative]::VirtualKey([uint16]0x2E, $true)
    )
    $size = [System.Runtime.InteropServices.Marshal]::SizeOf([type][KeyDropNative+INPUT])
    [void][KeyDropNative]::SendInput(2, $inputs, $size)
    Wait-WithPump -Milliseconds 150
}

# ---------------------------------------------------------------------------
# 1 本の試験
# ---------------------------------------------------------------------------

function Invoke-KeyDropRun {
    param(
        [string]$Text,
        [int]$CharsPerSecond,
        [scriptblock]$SendOne,
        [scriptblock]$ReadText,
        [scriptblock]$ResetText,
        [int]$SettleMs,
        # 文字列の読み戻し間隔（クリップボード経由は遅いので長めにする）
        [int]$PollMs = 100,
        # 打鍵後に Enter を送るか（Tsuzuri は Enter で確定してアプリへ出す）
        [string]$CommitKey = 'enter',
        # Direct モードでは確定 Enter がアプリに素通しされて改行になる。
        # 送信した文字列の差分には改行を含めないので、末尾の改行を落とす。
        [switch]$TrimTrailingNewline,
        # バースト送信の実体（未指定なら Unicode 送信）
        [scriptblock]$SendAll = $null,
        # 間隔 0 のバースト: 1 回の SendInput に全イベントを詰める
        [switch]$SingleCall
    )

    if ($ResetText) { & $ResetText }
    Wait-WithPump -Milliseconds 200

    $stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
    $accepted = 0
    $sentEvents = 0
    $timestamps = New-Object System.Collections.Generic.List[double]
    $intervalMs = 0.0
    if ($CharsPerSecond -gt 0) { $intervalMs = 1000.0 / $CharsPerSecond }

    $commitSent = $false
    $lastPump = 0.0
    $index = 0
    if ($SingleCall) {
        $timestamps.Add(0.0)
        if ($SendAll) { $outcome = & $SendAll $Text } else { $outcome = Send-UnicodeAll -Text $Text }
        $accepted = $outcome.Accepted
        $sentEvents = $outcome.Sent
    }
    else {
        foreach ($ch in $Text.ToCharArray()) {
            if ($intervalMs -gt 0) {
                $targetMs = $index * $intervalMs
                while ($stopwatch.Elapsed.TotalMilliseconds -lt $targetMs) {
                    if (($stopwatch.Elapsed.TotalMilliseconds - $lastPump) -ge 10) {
                        Invoke-MessagePump -Milliseconds 1
                        $lastPump = $stopwatch.Elapsed.TotalMilliseconds
                    }
                }
            }
            $timestamps.Add($stopwatch.Elapsed.TotalMilliseconds)
            $outcome = & $SendOne $ch
            $accepted += $outcome.Accepted
            $sentEvents += $outcome.Sent
            $index++
        }
    }
    if ($CommitKey -eq 'enter') {
        $outcome = Send-ReturnKey
        $accepted += $outcome.Accepted
        $sentEvents += $outcome.Sent
        $commitSent = $true
    }
    $sendDuration = $stopwatch.Elapsed.TotalMilliseconds

    # 文字が出きるまで待つ（LLM 変換の完了待ちを含む）
    # 変換後はローマ字より短くなり得るので、長さ一致では打ち切らない。
    # 「一定時間 伸びなくなった」でも打ち切る。
    $settleSw = [System.Diagnostics.Stopwatch]::StartNew()
    $received = ''
    $lastLength = -1
    $stablePollCount = 0
    while ($settleSw.Elapsed.TotalMilliseconds -lt $SettleMs) {
        Wait-WithPump -Milliseconds $PollMs
        $received = [string](& $ReadText)
        if ($received.Length -ge $Text.Length) { break }
        if ($received.Length -eq $lastLength) { $stablePollCount++ }
        else { $stablePollCount = 0; $lastLength = $received.Length }
        if ($stablePollCount -ge 3 -and $settleSw.Elapsed.TotalMilliseconds -ge 500) { break }
    }
    $settleWait = $settleSw.Elapsed.TotalMilliseconds

    if ($TrimTrailingNewline) {
        $received = $received.TrimEnd("`r", "`n")
    }

    $totalDuration = $stopwatch.Elapsed.TotalMilliseconds

    $gapMax = 0.0
    for ($i = 1; $i -lt $timestamps.Count; $i++) {
        $gap = $timestamps[$i] - $timestamps[$i - 1]
        if ($gap -gt $gapMax) { $gapMax = $gap }
    }
    $actualRate = 0.0
    if ($sendDuration -gt 0) { $actualRate = [Math]::Round($Text.Length * 1000.0 / $sendDuration, 1) }

    return [pscustomobject]@{
        SentChars     = $Text.Length
        SentEvents    = $sentEvents
        Accepted      = $accepted
        ReceivedChars = $received.Length
        Received      = $received
        SendMs        = [Math]::Round($sendDuration, 1)
        TotalMs       = [Math]::Round($totalDuration, 1)
        ActualRate    = $actualRate
        MaxGapMs      = [Math]::Round($gapMax, 1)
        SettleWaitMs  = [Math]::Round($settleWait, 1)
        CommitSent    = $commitSent
    }
}

# ---------------------------------------------------------------------------
# レポート
# ---------------------------------------------------------------------------

function Get-LogLength {
    param([string]$Path)
    if (-not $Path -or -not (Test-Path -LiteralPath $Path)) { return 0 }
    return [long](Get-Item -LiteralPath $Path).Length
}

function Get-HookCountFromLog {
    <#
      ログの $From バイト目以降だけを見て、最後に現れた「フック受信キー数」を返す。
      1 本ごとに増分だけを読むので、前の反復の値を拾わない。
    #>
    param([string]$Path, [string]$Pattern, [long]$From = 0)
    if (-not $Path -or -not $Pattern -or -not (Test-Path -LiteralPath $Path)) { return -1 }
    $stream = [System.IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite')
    try {
        if ($From -gt $stream.Length) { $From = 0 }
        [void]$stream.Seek($From, 'Begin')
        $reader = New-Object System.IO.StreamReader($stream, [System.Text.Encoding]::UTF8)
        $text = $reader.ReadToEnd()
    }
    finally {
        $stream.Dispose()
    }
    if (-not $text) { return -1 }
    $found = [regex]::Matches($text, $Pattern)
    if ($found.Count -eq 0) { return -1 }
    $last = $found[$found.Count - 1]
    if ($last.Groups.Count -gt 1) { return [int]$last.Groups[1].Value }
    return [int]$last.Value
}

# ---------------------------------------------------------------------------
# メイン
# ---------------------------------------------------------------------------

if ($SelfTest) {
    $results = Test-KeyDropLogic
    $failed = 0
    foreach ($r in $results) {
        $mark = if ($r.Ok) { 'ok  ' } else { 'FAIL' }
        if (-not $r.Ok) { $failed++ }
        Write-Host ("[{0}] {1,-24} {2}" -f $mark, $r.Name, $r.Detail)
    }
    Write-Host ''
    Write-Host ("自己試験: {0} 件中 {1} 件失敗" -f $results.Count, $failed)
    if ($failed -gt 0) { exit 1 } else { exit 0 }
}

if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot 'results' }

$corpus = New-RomajiCorpus -Length $Length -Seed $Seed -IncludeSpace:$IncludeSpace

# 期待文字列。Direct モードなら送信したローマ字がそのまま出る。
# Hiragana モードで変換後の文字列と比べたいときは -ExpectedFile に用意した本文を渡す
# （例: tsuzuri-win --sim に同じ文字列を流して確定結果を保存したもの）。
$expected = $corpus
if ($ExpectedFile) {
    if (-not (Test-Path -LiteralPath $ExpectedFile)) { throw "期待ファイルが見つからない: $ExpectedFile" }
    $expected = (Get-Content -LiteralPath $ExpectedFile -Raw).TrimEnd("`r", "`n")
    Write-Host ("期待文字列: {0}（{1} 文字）" -f $ExpectedFile, $expected.Length)
}

if ($DryRun) {
    Write-Host '=== 実行計画（DryRun: 送信しない） ==='
    $targetLabel = $Target
    if ($WindowTitle) { $targetLabel = "$Target ($WindowTitle)" }
    Write-Host ("対象      : {0}" -f $targetLabel)
    Write-Host ("エンジン  : {0}" -f $Engine)
    Write-Host ("送り方    : {0}" -f $SendMode)
    Write-Host ("IME       : {0}" -f $ImeMode)
    Write-Host ("文字列    : {0} 文字 / seed {1}" -f $corpus.Length, $Seed)
    Write-Host ("先頭40文字: {0}" -f $corpus.Substring(0, [Math]::Min(40, $corpus.Length)))
    foreach ($rate in $rateValues) {
        if ($rate -gt 0) {
            $interval = [Math]::Round(1000.0 / $rate, 2)
            $secondsPerRun = [Math]::Round($corpus.Length * $interval / 1000.0, 1)
            Write-Host ("  {0,3} 文字/秒 → 間隔 {1,6} ms / 1 反復 {2,6} 秒 × {3} 反復" -f $rate, $interval, $secondsPerRun, $Repeat)
        }
        else {
            Write-Host ("  burst（間隔 0） → 1 回の SendInput に {0} イベント × {1} 反復" -f ($corpus.Length * 2), $Repeat)
        }
    }
    $totalRuns = $rateValues.Count * $Repeat
    Write-Host ("合計 {0} 本。合否基準: 欠け 0 / 余剰 0 / 順序入れ替わり 0" -f $totalRuns)
    exit 0
}

# ここから下は Windows 実機のみ
if ($env:OS -ne 'Windows_NT') {
    Write-Host 'SendInput を使う試験は Windows でのみ実行できます（-SelfTest / -DryRun は可）。'
    exit 2
}

Write-Host ("アパートメント: {0}" -f [System.Threading.Thread]::CurrentThread.ApartmentState)
if ([System.Threading.Thread]::CurrentThread.ApartmentState -ne 'STA') {
    Write-Warning 'STA ではありません。WinForms/クリップボードが動かない場合があります。powershell.exe -STA で実行してください。'
}

Initialize-KeyDropNative

$editor = $null
$targetProcess = $null
$sendOne = $null
$readText = $null
$resetText = $null

$sendAll = $null
if ($SendMode -eq 'vk') {
    $sendOne = { param($c) Send-VkChar -Char $c }
    $sendAll = { param($t) Send-VkAll -Text $t }
}
else {
    $sendOne = { param($c) Send-UnicodeBurst -Char $c }
}

if ($Target -eq 'self') {
    $editor = New-TestEditor
    $readText = { $editor.Box.Text }
    $resetText = { $editor.Box.Clear(); [void]$editor.Box.Focus() }
}
else {
    Add-Type -AssemblyName System.Windows.Forms
    if (-not $WindowTitle) { throw "Target '$Target' には -WindowTitle が必要です。" }
    $targetProcess = Get-TargetWindowHandle -TitlePattern $WindowTitle
    Focus-TargetWindow -Process $targetProcess
    $readText = { Read-TargetTextViaClipboard }
    $resetText = { Clear-TargetText }
}

if ($ToggleIme) {
    Write-Host 'IME モードを Ctrl+Space で切り替える（-ToggleIme）'
    Send-ToggleImeChord
}

# ---------------------------------------------------------------------------
# 妥当性ゲート
# ---------------------------------------------------------------------------
# 現状の Tsuzuri は LLKHF_INJECTED の付いた入力を無視する（win32_hook.rs）。
# そのまま回すと「何も変換されていないのに欠け 0」という無意味な PASS になる。
# 短い文字列を 1 本流し、注入キーが実際に処理されていることを先に確かめる。
$smokeLine = 'skip'
if (-not $SkipSmokeCheck) {
    $probe = 'kakikukeko'
    $probeSettle = $SettleMs
    if ($probeSettle -gt 3000) { $probeSettle = 3000 }
    $probeRun = Invoke-KeyDropRun -Text $probe -CharsPerSecond 25 -SendOne $sendOne `
        -ReadText $readText -ResetText $resetText -SettleMs $probeSettle -PollMs 200 `
        -CommitKey $CommitKey
    $probeText = $probeRun.Received
    Write-Host ("妥当性ゲート: 送信 '{0}' / 受信 '{1}'" -f $probe, $probeText)
    if ([string]::IsNullOrWhiteSpace($probeText)) {
        Write-Host '測定不能: 何も出ていない。Tsuzuri の起動・フック・確定（Enter）を確認する。'
        exit 2
    }
    if ($ImeMode -eq 'direct') {
        if ($probeText.Trim() -cne $probe) {
            Write-Host '測定不能: Direct（素通し）モードのはずが、素のローマ字が出ていない。'
            Write-Host '  手動で Ctrl+Space を押してモードを Direct に切り替えてから再実行する。'
            exit 2
        }
        $smokeLine = "OK direct（'$probe' → '$probeText'）"
    }
    else {
        if ($probeText.Trim() -ceq $probe) {
            Write-Host '測定不能: 素のローマ字がそのまま出ている。'
            Write-Host '  SendInput の注入キー（LLKHF_INJECTED）を Tsuzuri が無視しているため、このままでは何も測れない。'
            Write-Host '  Tsuzuri を --test-accept-injected --test-trace-log <path> 付きで起動しているか確認する（既定 OFF）。'
            Write-Host '  送り方は -SendMode vk（Unicode 注入はフックに届いても translate_vk の対象外）。'
            Write-Host '  Direct モード（素通し）で測るなら -ImeMode direct を付ける。'
            Write-Host '  詳細: docs/TESTS.md 2.8'
            exit 2
        }
        $smokeLine = "OK hiragana（'$probe' → '$probeText'）"
    }
}

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$jsonlPath = Join-Path $OutDir 'runs.jsonl'
$csvPath = Join-Path $OutDir 'summary.csv'
$reportPath = Join-Path $OutDir 'report.md'
Remove-Item -LiteralPath $jsonlPath -ErrorAction SilentlyContinue

$rows = New-Object System.Collections.Generic.List[object]
$runId = 0
$failCount = 0

foreach ($rate in $rateValues) {
    for ($rep = 1; $rep -le $Repeat; $rep++) {
        $runId++
        $pollMs = 100
        if ($Target -ne 'self') { $pollMs = 500 }
        $logFrom = Get-LogLength -Path $AppLog
        $run = Invoke-KeyDropRun -Text $corpus -CharsPerSecond $rate -SendOne $sendOne `
            -ReadText $readText -ResetText $resetText -SettleMs $SettleMs -PollMs $pollMs `
            -CommitKey $CommitKey -SendAll $sendAll -SingleCall:($rate -le 0) `
            -TrimTrailingNewline:($ImeMode -eq 'direct' -and $CommitKey -eq 'enter')

        $diff = Compare-KeyDropText -Expected $expected -Actual $run.Received
        $hookCount = Get-HookCountFromLog -Path $AppLog -Pattern $HookPattern -From $logFrom
        $expectedHook = $corpus.Length
        if ($CommitKey -eq 'enter') { $expectedHook++ }
        $verdict = Get-KeyDropVerdict -Diff $diff -SentCount $run.SentEvents `
            -AcceptedCount $run.Accepted -ExpectedHookCount $expectedHook -ActualHookCount $hookCount

        $row = [pscustomobject]@{
            Timestamp       = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
            RunId           = $runId
            Target          = $Target
            Engine          = $Engine
            Rate            = $(if ($rate -gt 0) { $rate } else { 'burst' })
            Repeat          = $rep
            Seed            = $Seed
            Length          = $corpus.Length
            ExpectedChars   = $expected.Length
            ImeMode         = $ImeMode
            SentEvents      = $run.SentEvents
            Accepted        = $run.Accepted
            HookCount       = $hookCount
            ReceivedChars   = $run.ReceivedChars
            Missing         = $diff.MissingCount
            Extra           = $diff.ExtraCount
            Misplaced       = $diff.MisplacedCount
            FirstMismatch   = $diff.FirstMismatchIndex
            ActualRate      = $run.ActualRate
            MaxGapMs        = $run.MaxGapMs
            SendMs          = $run.SendMs
            TotalMs         = $run.TotalMs
            Verdict         = $(if ($verdict.Pass) { 'PASS' } else { 'FAIL' })
            Reasons         = ($verdict.Reasons -join ' / ')
        }
        $rows.Add($row)

        $line = $row | ConvertTo-Json -Compress -Depth 4
        Add-Content -LiteralPath $jsonlPath -Value $line -Encoding UTF8

        $mark = if ($verdict.Pass) { 'PASS' } else { 'FAIL' }
        if (-not $verdict.Pass) {
            $failCount++
            Write-Host ("[{0}] run {1,3} rate {2,5} rep {3,2}: 欠け{4} 余剰{5} 入替{6}" -f $mark, $runId, $row.Rate, $rep, $diff.MissingCount, $diff.ExtraCount, $diff.MisplacedCount)
            Write-Host (Format-KeyDropDiff -Expected $expected -Actual $run.Received)
            Write-Host ("      理由: {0}" -f $row.Reasons)
        }
        else {
            Write-Host ("[{0}] run {1,3} rate {2,5} rep {3,2}: {4} 文字 / 実測 {5} 文字毎秒" -f $mark, $runId, $row.Rate, $rep, $run.ReceivedChars, $run.ActualRate)
        }
    }
}

$rows | Export-Csv -LiteralPath $csvPath -NoTypeInformation -Encoding UTF8

$summary = @()
$summary += "# キー取りこぼし試験レポート"
$summary += ''
$summary += "- 日時: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
$summary += "- 対象: $Target $(if ($WindowTitle) { "($WindowTitle)" }) / エンジン: $Engine"
$summary += "- 文字列: $($corpus.Length) 文字 / seed $Seed"
$summary += "- 妥当性ゲート: $smokeLine"
$summary += "- 確定キー: $CommitKey / 送り方: $SendMode / IME: $ImeMode"
$summary += "- 期待文字数: $($expected.Length)（送信 $($corpus.Length)）"
$summary += "- 実行: $runId 本 / FAIL: $failCount 本"
$summary += ''
$summary += '| rate | rep | 受信文字 | 欠け | 余剰 | 入替 | 実測速度 | 最大間隔 | 判定 |'
$summary += '|---|---|---|---|---|---|---|---|---|'
foreach ($r in $rows) {
    $summary += ("| {0} | {1} | {2} | {3} | {4} | {5} | {6} | {7} | {8} |" -f `
            $r.Rate, $r.Repeat, $r.ReceivedChars, $r.Missing, $r.Extra, $r.Misplaced, $r.ActualRate, $r.MaxGapMs, $r.Verdict)
}
$summary | Set-Content -LiteralPath $reportPath -Encoding UTF8

if ($editor) { $editor.Form.Close() }

Write-Host ''
Write-Host ("レポート: {0}" -f $reportPath)
Write-Host ("CSV     : {0}" -f $csvPath)
Write-Host ("生ログ  : {0}" -f $jsonlPath)
Write-Host ("合計 {0} 本 / FAIL {1} 本" -f $runId, $failCount)

if ($failCount -gt 0) { exit 1 } else { exit 0 }
