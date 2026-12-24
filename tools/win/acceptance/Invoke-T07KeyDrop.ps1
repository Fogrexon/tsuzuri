<#
.SYNOPSIS
  T-07（高速入力のキー取りこぼし）を windows-latest 上で実行するオーケストレータ。

.DESCRIPTION
  モード:
    hiragana  : Hiragana モード。期待文字列は tsuzuri-win --sim に同じ 200 文字を流して生成し、
                ハーネスに -ExpectedFile で渡す。妥当性ゲート（変換されること）を通る。
    direct    : Direct モード。ハーネスが Ctrl+Space（-ToggleIme）で切替え、受信文字列 = 送信文字列で比較。
    off-check : テストモード OFF（--test-accept-injected なし）でハーネスを 1 本だけ流し、
                妥当性ゲートが exit 2 で止まることを確認する（負の対照）。

  IME の起動・停止、ログの保存、ハーネスの起動まで面倒を見る。
  結果は OutDir\t07-summary.json。終了コード 0=合格、1=不合格、2=環境/起動の問題。
#>
#Requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [string]$OutDir = '',
    [ValidateSet('hiragana', 'direct', 'off-check')][string]$Mode = 'direct',
    [string]$Rates = '25,50,100',
    [int]$Repeat = 10,
    [int]$SettleMs = 5000,
    [string]$HookPattern = 'hook received keys=(\d+)',
    # エンジンのラベル（ハーネス -Engine に渡す記録用）
    [string]$EngineLabel = 'fixed-dummy',
    # 指定すると OpenAI 互換スタブ等を TSUZURI_ENDPOINT / TSUZURI_MODEL に設定して実行
    # （--sim の期待値生成と IME の両方に効かせる。未指定なら FixedDummy）
    [string]$LlmBaseUrl = '',
    [string]$LlmModel = '',
    # 指定すると同梱の stub_openai_server.py を python で起動して LlmBaseUrl/LlmModel を自動設定し、
    # 終了時に止める（T-07 の「LLM 変換待ちを挟む」条件用）
    [string]$StubPort = '',
    [int]$StubDelayMs = 200
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot ('results\t07-' + $Mode) }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$script:OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$script:Exe = (Resolve-Path -LiteralPath $ExePath).Path
$script:Harness = Join-Path $PSScriptRoot '..\keydrop\Invoke-KeyDropTest.ps1'
$script:Harness = (Resolve-Path -LiteralPath $script:Harness).Path
$script:Module = Join-Path $PSScriptRoot '..\keydrop\KeyDrop.Diff.psm1'
$script:Pwsh = (Get-Command pwsh).Source

Import-Module $script:Module -Force
$corpus = New-RomajiCorpus -Length 200 -Seed 20261224

$script:TracePath = Join-Path $script:OutDir 'tsuzuri-trace.jsonl'
$script:ErrPath = Join-Path $script:OutDir 'tsuzuri-stderr.log'
$script:OutLogPath = Join-Path $script:OutDir 'tsuzuri-stdout.log'

function Read-SharedText {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return '' }
    $fs = [System.IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite')
    try {
        $sr = New-Object System.IO.StreamReader($fs, [System.Text.Encoding]::UTF8)
        return $sr.ReadToEnd()
    }
    finally { $fs.Dispose() }
}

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
    return [pscustomobject]@{ StdOut = $outTask.Result; StdErr = $errTask.Result; ExitCode = $p.ExitCode }
}

function Stop-Tsuzuri {
    Get-Process -Name 'tsuzuri-win' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400
}

function Start-Tsuzuri {
    param([string]$ArgString, [string]$ErrPath, [string]$OutPath)
    return Start-Process -FilePath $script:Exe -ArgumentList $ArgString `
        -RedirectStandardOutput $OutPath -RedirectStandardError $ErrPath -PassThru -WindowStyle Hidden
}

$env:TSUZURI_LEARNING_ENABLED = 'false'
foreach ($name in @('TSUZURI_ENDPOINT', 'TSUZURI_MODEL', 'TSUZURI_PROMPT_FORMAT', 'TSUZURI_ENTER_BEHAVIOR', 'TSUZURI_CONFIG')) {
    Remove-Item -Path ("Env:" + $name) -ErrorAction SilentlyContinue
}
$script:StubProc = $null

function Stop-Stub {
    if ($script:StubProc -and -not $script:StubProc.HasExited) {
        Stop-Process -Id $script:StubProc.Id -Force -ErrorAction SilentlyContinue
    }
}

if ($StubPort) {
    if (-not $LlmBaseUrl) { $LlmBaseUrl = "http://127.0.0.1:$StubPort" }
    if (-not $LlmModel) { $LlmModel = 'stub-echo' }
    if ($EngineLabel -eq 'fixed-dummy') { $EngineLabel = 'local-llm' }
    $stubScript = Join-Path $PSScriptRoot 'stub_openai_server.py'
    $stubLog = Join-Path $script:OutDir 'stub-openai.log'
    $stubOut = Join-Path $script:OutDir 'stub-out.log'
    $stubErr = Join-Path $script:OutDir 'stub-err.log'
    $script:StubProc = Start-Process -FilePath 'python' -ArgumentList @($stubScript, $StubPort, [string]$StubDelayMs, $stubLog) `
        -PassThru -WindowStyle Hidden -RedirectStandardOutput $stubOut -RedirectStandardError $stubErr
    $ready = $false
    for ($i = 0; $i -lt 60 -and -not $ready; $i++) {
        Start-Sleep -Milliseconds 200
        try {
            $r = Invoke-WebRequest -Uri ($LlmBaseUrl + '/v1/models') -UseBasicParsing -TimeoutSec 2 -ErrorAction Stop
            $ready = ($r.StatusCode -eq 200)
        }
        catch { }
    }
    if (-not $ready) {
        Write-Host 'stub OpenAI サーバが起動しない'
        Stop-Stub
        exit 2
    }
}
if ($LlmBaseUrl) { $env:TSUZURI_ENDPOINT = $LlmBaseUrl }
if ($LlmModel) { $env:TSUZURI_MODEL = $LlmModel }

$result = [ordered]@{
    Mode        = $Mode
    Engine      = $EngineLabel
    LlmBaseUrl  = $LlmBaseUrl
    Timestamp   = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
    ExePath     = $script:Exe
    Commit      = $env:GITHUB_SHA
    Rates       = $Rates
    Repeat      = $Repeat
    SettleMs    = $SettleMs
    CorpusLen   = $corpus.Length
    Pass        = $false
    ExitCode    = -1
    Detail      = ''
    HarnessOut  = ''
}

if ($Mode -eq 'off-check') {
    # 妥当性ゲートがテストモード OFF で止まること（負の対照）
    Stop-Tsuzuri
    $ime = Start-Tsuzuri -ArgString '' -ErrPath $script:ErrPath -OutPath $script:OutLogPath
    Start-Sleep -Milliseconds 900
    $result.Alive = -not $ime.HasExited
    $harnessOut = Join-Path $script:OutDir 'harness-offcheck'
    $outLines = & $script:Pwsh -NoProfile -STA -File $script:Harness `
        -Target self -SendMode vk -ImeMode hiragana -Rates '50' -Repeat 1 -SettleMs 3000 `
        -OutDir $harnessOut 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    $text = ($outLines -join "`n")
    [System.IO.File]::WriteAllText((Join-Path $script:OutDir 'harness-output.log'), $text, (New-Object System.Text.UTF8Encoding($false)))
    Stop-Tsuzuri
    $gateStopped = ($code -eq 2)
    $saidCannotMeasure = ($text -match '測定不能')
    $result.ExitCode = $code
    $result.Pass = ($gateStopped -and $saidCannotMeasure)
    $result.Detail = ("harness_exit={0} saidCannotMeasure={1}" -f $code, $saidCannotMeasure)
    $result.HarnessOut = $text
}
else {
    $expectedPath = ''
    if ($Mode -eq 'hiragana') {
        $sim = Invoke-TsuzuriSim -Line $corpus
        $m = [regex]::Matches($sim.StdOut, 'COMMIT => (.+)')
        if ($m.Count -eq 0) {
            $result.Detail = 'sim から COMMIT を取得できない'
            $result.ExitCode = 2
            $result | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $script:OutDir 't07-summary.json') -Encoding UTF8
            Write-Host $result.Detail
            Stop-Stub
            exit 2
        }
        $expected = $m[$m.Count - 1].Groups[1].Value.Trim()
        $expectedPath = Join-Path $script:OutDir 'expected.txt'
        [System.IO.File]::WriteAllText($expectedPath, $expected, (New-Object System.Text.UTF8Encoding($false)))
        $result.ExpectedLen = $expected.Length
    }

    Stop-Tsuzuri
    Remove-Item -LiteralPath $script:TracePath, $script:ErrPath, $script:OutLogPath -ErrorAction SilentlyContinue
    $argString = "--test-accept-injected --test-trace-log `"$($script:TracePath)`""
    $ime = Start-Tsuzuri -ArgString $argString -ErrPath $script:ErrPath -OutPath $script:OutLogPath
    Start-Sleep -Milliseconds 900
    $result.AliveAtStart = -not $ime.HasExited

    $harnessOut = Join-Path $script:OutDir 'harness'
    $hArgs = @(
        '-Target', 'self', '-SendMode', 'vk', '-ImeMode', $Mode,
        '-Engine', $EngineLabel,
        '-Rates', $Rates, '-Repeat', [string]$Repeat, '-SettleMs', [string]$SettleMs,
        '-OutDir', $harnessOut, '-AppLog', $script:TracePath, '-HookPattern', $HookPattern
    )
    if ($Mode -eq 'direct') { $hArgs += '-ToggleIme' }
    if ($Mode -eq 'hiragana') { $hArgs += @('-ExpectedFile', $expectedPath) }

    $outLines = & $script:Pwsh -NoProfile -STA -File $script:Harness @hArgs 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    $text = ($outLines -join "`n")
    [System.IO.File]::WriteAllText((Join-Path $script:OutDir 'harness-output.log'), $text, (New-Object System.Text.UTF8Encoding($false)))

    $imeAliveAtEnd = -not $ime.HasExited
    $stderrTail = ''
    $errText = Read-SharedText -Path $script:ErrPath
    if ($errText.Length -gt 1500) { $stderrTail = $errText.Substring($errText.Length - 1500) } else { $stderrTail = $errText }
    Stop-Tsuzuri

    $result.ExitCode = $code
    $result.AliveAtEnd = $imeAliveAtEnd
    $result.HarnessOut = $text
    $result.StderrTail = $stderrTail
    $result.Pass = ($code -eq 0)
    $result.Detail = ("harness_exit={0} ime_alive_start={1} ime_alive_end={2}" -f $code, $result.AliveAtStart, $imeAliveAtEnd)
}

$result | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $script:OutDir 't07-summary.json') -Encoding UTF8

Write-Host ''
Write-Host ("=== T-07 summary ({0}) ===" -f $Mode)
Write-Host ("Pass={0} ExitCode={1} {2}" -f $result.Pass, $result.ExitCode, $result.Detail)
Write-Host $result.HarnessOut
if ($result.Contains('StderrTail') -and $result.StderrTail) {
    Write-Host '--- tsuzuri stderr tail ---'
    Write-Host $result.StderrTail
}
Stop-Stub
if ($result.Pass) { exit 0 } elseif ($result.ExitCode -eq 2) { exit 2 } else { exit 1 }
