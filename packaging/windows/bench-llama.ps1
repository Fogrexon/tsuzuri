#Requires -Version 5.1
<#
.SYNOPSIS
    Measure a bundled llama-server.exe + GGUF (startup, conversions, 30-char latency).

.DESCRIPTION
    Used to choose the llama.cpp Windows build bundled in the Tsuzuri installer
    (CPU vs Vulkan). Starts llama-server with the given model, checks /health and
    /v1/models, runs the T-11 conversions (nihongo -> 日本語, ashita -> 明日), then
    measures /completion latency for a 30-character kana prompt and a clean
    prompt. Writes results.json / report.md and the server logs to OutDir.

    This measures the server request latency, not the full app Enter->commit
    latency. Run tools\win\acceptance\Invoke-RealModelE2E.ps1 separately for the
    end-to-end app check.

.PARAMETER ServerExe
    Path to llama-server.exe.

.PARAMETER ModelPath
    Path to the GGUF model.

.PARAMETER Label
    Label used in the output file names and report (e.g. cpu, vulkan).

.PARAMETER OutDir
    Output directory. Defaults to .\llama-bench-<Label>.

.PARAMETER Repeat
    Number of latency requests per prompt (default 30).

.PARAMETER ServerArgs
    Extra arguments appended to the server command line (e.g. '-ngl 99').

.PARAMETER StartupTimeoutMs
    How long to wait for /health (default 180000).
#>
param(
    [Parameter(Mandatory = $true)][string]$ServerExe,
    [Parameter(Mandatory = $true)][string]$ModelPath,
    [string]$Label = 'llama',
    [string]$OutDir = '',
    [int]$Repeat = 30,
    [string]$ServerArgs = '',
    [int]$StartupTimeoutMs = 180000
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }

$script:Server = (Resolve-Path -LiteralPath $ServerExe).Path
$script:Model = (Resolve-Path -LiteralPath $ModelPath).Path
if (-not $OutDir) { $OutDir = Join-Path (Get-Location) "llama-bench-$Label" }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$script:OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$script:Stdout = Join-Path $script:OutDir "$Label-server.out.log"
$script:Stderr = Join-Path $script:OutDir "$Label-server.err.log"

# 30-character kana prompt (one typo; from the held-out typo1 set, business-004)
$script:Prompt30 = [string]::Concat([char]0xEE00, 'ウリアゲハゼンネンドウキヒデハチパーセントゾウカシマサヒタ。', [char]0xEE01)
# 29-character clean prompt (same sentence without the typo)
$script:PromptClean = [string]::Concat([char]0xEE00, 'ウリアゲハゼンネンドウキヒデハチパーセントゾウカシマシタ。', [char]0xEE01)
$script:PromptNihongo = [string]::Concat([char]0xEE00, 'ニホンゴ', [char]0xEE01)
$script:PromptAshita = [string]::Concat([char]0xEE00, 'アシタ', [char]0xEE01)

function Get-FreeTcpPort {
    $l = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 0)
    $l.Start()
    $p = $l.LocalEndpoint.Port
    $l.Stop()
    return $p
}

function Invoke-JsonPost {
    param([string]$Url, [string]$Json, [int]$TimeoutMs = 120000)
    $wc = New-Object System.Net.WebClient
    $wc.Encoding = [System.Text.Encoding]::UTF8
    $wc.Headers.Add('Content-Type', 'application/json; charset=utf-8')
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($Json)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    try {
        $resp = $wc.UploadData($Url, 'POST', $bytes)
    } finally {
        $sw.Stop()
        $wc.Dispose()
    }
    $text = [System.Text.Encoding]::UTF8.GetString($resp)
    return @{ Ms = $sw.Elapsed.TotalMilliseconds; Text = $text }
}

function Invoke-Completion {
    param([string]$Prompt, [int]$NPredict)
    $body = @{
        prompt      = $Prompt
        temperature = 0.0
        top_k       = 1
        n_predict   = $NPredict
        stop        = @("`n", [string][char]0xEE00)
        cache_prompt = $false
    } | ConvertTo-Json -Compress
    $r = Invoke-JsonPost -Url "http://127.0.0.1:$($script:Port)/completion" -Json $body
    $d = $r.Text | ConvertFrom-Json
    $content = [string]$d.content
    return @{ Ms = $r.Ms; Content = $content.Trim(); Json = $r.Text }
}

function Get-Percentile {
    param([double[]]$Values, [double]$P)
    if ($Values.Count -eq 0) { return 0 }
    $sorted = $Values | Sort-Object
    $idx = [Math]::Min($sorted.Count - 1, [Math]::Max(0, [int][Math]::Ceiling($P / 100.0 * $sorted.Count) - 1))
    return [double]$sorted[$idx]
}

$script:Port = Get-FreeTcpPort
$argList = @('-m', $script:Model, '--host', '127.0.0.1', '--port', "$($script:Port)", '--ctx-size', '512', '--metrics', '--no-webui')
if ($ServerArgs.Trim()) { $argList += ($ServerArgs.Trim() -split '\s+') }

$result = [ordered]@{
    label = $Label
    server_exe = $script:Server
    server_exe_sha256 = (Get-FileHash -LiteralPath $script:Server -Algorithm SHA256).Hash.ToLower()
    model = $script:Model
    model_sha256 = (Get-FileHash -LiteralPath $script:Model -Algorithm SHA256).Hash.ToLower()
    server_args = $ServerArgs
    repeat = $Repeat
    started = $false
    health = $false
    conversions = [ordered]@{}
    latency = [ordered]@{}
    errors = @()
}

$proc = $null
try {
    $proc = Start-Process -FilePath $script:Server -ArgumentList $argList `
        -RedirectStandardOutput $script:Stdout -RedirectStandardError $script:Stderr `
        -PassThru -WindowStyle Hidden
    $deadline = (Get-Date).AddMilliseconds($StartupTimeoutMs)
    while ((Get-Date) -lt $deadline) {
        if ($proc.HasExited) {
            throw "llama-server exited early (exit code $($proc.ExitCode))"
        }
        try {
            $h = Invoke-WebRequest -Uri "http://127.0.0.1:$($script:Port)/health" -UseBasicParsing -TimeoutSec 2
            if ($h.StatusCode -eq 200) { $result.health = $true; break }
        } catch { }
        Start-Sleep -Milliseconds 500
    }
    if (-not $result.health) { throw "llama-server did not become healthy within $StartupTimeoutMs ms" }
    $result.started = $true

    try {
        $modelsResp = Invoke-WebRequest -Uri "http://127.0.0.1:$($script:Port)/v1/models" -UseBasicParsing -TimeoutSec 10
        $modelsJson = $modelsResp.Content | ConvertFrom-Json
        $m0 = $modelsJson.data | Select-Object -First 1
        $result.models = @{ id = [string]$m0.id; n_ctx = $m0.meta.n_ctx; n_params = $m0.meta.n_params; n_vocab = $m0.meta.n_vocab }
    } catch {
        $result.errors += "models: $($_.Exception.Message)"
    }

    # Warmup (2 requests)
    [void](Invoke-Completion -Prompt $script:PromptClean -NPredict 42)
    [void](Invoke-Completion -Prompt $script:PromptAshita -NPredict 18)

    # T-11 conversions
    $r1 = Invoke-Completion -Prompt $script:PromptNihongo -NPredict 17
    $r2 = Invoke-Completion -Prompt $script:PromptAshita -NPredict 18
    $result.conversions.nihongo = @{ expected = '日本語'; actual = $r1.Content; pass = ($r1.Content -like '*日本語*'); ms = [Math]::Round($r1.Ms, 1) }
    $result.conversions.ashita = @{ expected = '明日'; actual = $r2.Content; pass = ($r2.Content -like '*明日*'); ms = [Math]::Round($r2.Ms, 1) }

    # Latency: 30-char typo prompt and clean prompt
    foreach ($case in @(
            @{ Name = 'typo30'; Prompt = $script:Prompt30; NPredict = 42 },
            @{ Name = 'clean29'; Prompt = $script:PromptClean; NPredict = 42 }
        )) {
        $ms = New-Object System.Collections.Generic.List[double]
        $outs = New-Object System.Collections.Generic.List[string]
        for ($i = 0; $i -lt $Repeat; $i++) {
            $r = Invoke-Completion -Prompt $case.Prompt -NPredict $case.NPredict
            $ms.Add($r.Ms)
            $outs.Add($r.Content)
        }
        $arr = $ms.ToArray()
        $result.latency[$case.Name] = [ordered]@{
            n = $Repeat
            p50_ms = [Math]::Round((Get-Percentile -Values $arr -P 50), 1)
            p95_ms = [Math]::Round((Get-Percentile -Values $arr -P 95), 1)
            min_ms = [Math]::Round(($arr | Measure-Object -Minimum).Minimum, 1)
            max_ms = [Math]::Round(($arr | Measure-Object -Maximum).Maximum, 1)
            sample_output = $outs[0]
            all_same = (@($outs | Select-Object -Unique).Count -eq 1)
        }
    }

    # Backend evidence from the server log
    $logText = ''
    foreach ($p in @($script:Stdout, $script:Stderr)) {
        if (Test-Path -LiteralPath $p) { $logText += (Get-Content -LiteralPath $p -Raw -ErrorAction SilentlyContinue) }
    }
    $backendLines = @()
    foreach ($line in ($logText -split "`r?`n")) {
        if ($line -match 'Vulkan|vulkan|using device|ggml_backend|offloaded|CPU backend|backend.*CPU') {
            $backendLines += $line.Trim()
        }
    }
    $result.backend_log = @($backendLines | Select-Object -First 25)
}
catch {
    $result.errors += $_.Exception.Message
}
finally {
    if ($proc -and -not $proc.HasExited) {
        try { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue } catch { }
    }
}

$jsonPath = Join-Path $script:OutDir "$Label-results.json"
$result | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $jsonPath -Encoding UTF8

$lines = @()
$lines += "# llama-server bench: $Label"
$lines += ""
$lines += "- server: ``$($script:Server)``"
$lines += "- server_sha256: ``$($result.server_exe_sha256)``"
$lines += "- model_sha256: ``$($result.model_sha256)``"
$lines += "- server_args: ``$ServerArgs``"
$lines += "- health: $($result.health) started: $($result.started)"
if ($result.Contains('models') -and $result.models) {
    $lines += "- models: id=$($result.models.id) n_ctx=$($result.models.n_ctx) n_params=$($result.models.n_params) n_vocab=$($result.models.n_vocab)"
}
$lines += "- conversions:"
foreach ($k in $result.conversions.Keys) {
    $c = $result.conversions[$k]
    $lines += "  - $k expected=$($c.expected) actual=``$($c.actual)`` pass=$($c.pass) ms=$($c.ms)"
}
$lines += "- latency (server /completion request time, N=$Repeat):"
foreach ($k in $result.latency.Keys) {
    $l = $result.latency[$k]
    $lines += "  - $k p50=$($l.p50_ms)ms p95=$($l.p95_ms)ms min=$($l.min_ms)ms max=$($l.max_ms)ms all_same=$($l.all_same) sample=``$($l.sample_output)``"
}
if ($result.errors.Count -gt 0) {
    $lines += "- errors:"
    foreach ($e in $result.errors) { $lines += "  - $e" }
}
$lines += "- backend log lines:"
foreach ($bl in @($result.backend_log)) { $lines += "  - ``$bl``" }
$mdPath = Join-Path $script:OutDir "$Label-report.md"
$lines -join "`r`n" | Set-Content -LiteralPath $mdPath -Encoding UTF8
Write-Host ($lines -join "`n")
if ($result.errors.Count -gt 0) { exit 1 }
