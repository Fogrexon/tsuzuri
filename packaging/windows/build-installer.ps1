#Requires -Version 5.1
<#
.SYNOPSIS
    Build the self-contained Tsuzuri Windows installer with NSIS.

.DESCRIPTION
    Requires NSIS 3.x (makensis). On GitHub's windows-latest runner NSIS is
    installed (or installed via Chocolatey) before this script is called.

    The installer bundles:
      - tsuzuri-win.exe and tsuzuri_tsf.dll (must be built already)
      - llama-server.exe and its DLLs from -LlamaDir (llama.cpp official build)
      - the GGUF model from -ModelGguf (verified against -ModelSha256)
      - VC++ runtime DLLs (from -VcRuntimeDir, or System32 if omitted)
      - NOTICES.txt, MODEL_CARD.md, LICENSE files, README, tsuzuri.example.toml

    On first install it writes %APPDATA%\tsuzuri\tsuzuri.toml pointing at the
    bundled llama-server.exe and model (existing config is never overwritten).

.PARAMETER Version
    MAJOR.MINOR.PATCH version, matching the workspace Cargo.toml version.

.PARAMETER ExePath
    Optional path to tsuzuri-win.exe. Defaults to target\release\tsuzuri-win.exe.

.PARAMETER TsfDllPath
    Optional path to tsuzuri_tsf.dll. Defaults to target\release\tsuzuri_tsf.dll.

.PARAMETER LlamaDir
    Directory containing llama-server.exe and the required DLLs (the extracted
    official llama.cpp Windows build, e.g. llama-b13712-bin-win-cpu-x64).

.PARAMETER ModelGguf
    Path to the GGUF model to bundle.

.PARAMETER ModelSha256
    Expected SHA-256 of the model (lowercase hex). The build fails on mismatch.

.PARAMETER VcRuntimeDir
    Optional directory containing msvcp140.dll / vcruntime140.dll /
    vcruntime140_1.dll. Defaults to %SystemRoot%\System32.

.PARAMETER SidecarExtraArgs
    TOML array elements written to [sidecar] extra_args.

.PARAMETER OutDir
    Optional output directory. Defaults to <repo>\dist.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$ExePath = "",
    [string]$TsfDllPath = "",
    [string]$OutDir = "",
    [string]$LlamaDir = "",
    [string]$ModelGguf = "",
    [string]$ModelSha256 = "6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04",
    [string]$VcRuntimeDir = "",
    [string]$SidecarExtraArgs = '"--ctx-size", "512", "--metrics", "--no-webui"',
    [string]$ModelName = "zenz-v3.2-small-tsuzuri-typo"
)

$ErrorActionPreference = "Stop"

if ($Version -notmatch '^(\d+)\.(\d+)\.(\d+)$') {
    throw "Version must be MAJOR.MINOR.PATCH (got '$Version')"
}
$versionNum = "$($Matches[1]).$($Matches[2]).$($Matches[3]).0"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if (-not $ExePath) { $ExePath = Join-Path $repoRoot "target\release\tsuzuri-win.exe" }
if (-not $TsfDllPath) { $TsfDllPath = Join-Path $repoRoot "target\release\tsuzuri_tsf.dll" }
if (-not $OutDir) { $OutDir = Join-Path $repoRoot "dist" }

if (-not $LlamaDir) { throw "-LlamaDir is required (directory with llama-server.exe and its DLLs)" }
if (-not $ModelGguf) { throw "-ModelGguf is required (path to the GGUF model to bundle)" }
if (-not (Test-Path $LlamaDir -PathType Container)) { throw "LlamaDir not found: $LlamaDir" }
if (-not (Test-Path $ModelGguf -PathType Leaf)) { throw "ModelGguf not found: $ModelGguf" }
if (-not (Test-Path $ExePath -PathType Leaf)) {
    throw "Release exe not found: $ExePath (run 'cargo build --release -p tsuzuri-win -p tsuzuri-tsf' first)"
}
if (-not (Test-Path $TsfDllPath -PathType Leaf)) {
    throw "TSF DLL not found: $TsfDllPath (run 'cargo build --release -p tsuzuri-win -p tsuzuri-tsf' first)"
}
$ExePath = (Resolve-Path $ExePath).Path
$TsfDllPath = (Resolve-Path $TsfDllPath).Path
$LlamaDir = (Resolve-Path $LlamaDir).Path
$ModelGguf = (Resolve-Path $ModelGguf).Path

# Required llama.cpp files (ggml-cpu-*.dll are wildcarded in the NSIS script)
$llamaRequired = @(
    "llama-server.exe", "llama-server-impl.dll", "llama-common.dll", "llama.dll",
    "mtmd.dll", "ggml.dll", "ggml-base.dll", "libomp.dll"
)
foreach ($f in $llamaRequired) {
    if (-not (Test-Path (Join-Path $LlamaDir $f) -PathType Leaf)) {
        throw "Required llama.cpp file missing in LlamaDir: $f"
    }
}
if (-not (Get-ChildItem -LiteralPath $LlamaDir -Filter "ggml-cpu-*.dll" | Select-Object -First 1)) {
    throw "ggml-cpu-*.dll missing in LlamaDir"
}

# Verify the model before bundling
$modelSha = (Get-FileHash -LiteralPath $ModelGguf -Algorithm SHA256).Hash.ToLower()
$modelSize = (Get-Item -LiteralPath $ModelGguf).Length
Write-Host "model  : $ModelGguf ($modelSize bytes, sha256=$modelSha)"
if ($ModelSha256 -and $modelSha -ne $ModelSha256.ToLower()) {
    throw "Model SHA-256 mismatch: got $modelSha, expected $($ModelSha256.ToLower())"
}

# Stage just the VC++ runtime DLLs we bundle (System32 has many unrelated DLLs)
$vcrtStage = Join-Path $repoRoot "target\installer-vcrt"
if (Test-Path $vcrtStage) { Remove-Item -LiteralPath $vcrtStage -Recurse -Force }
New-Item -ItemType Directory -Path $vcrtStage -Force | Out-Null
if (-not $VcRuntimeDir) { $VcRuntimeDir = Join-Path $env:SystemRoot "System32" }
if (-not (Test-Path $VcRuntimeDir -PathType Container)) { throw "VcRuntimeDir not found: $VcRuntimeDir" }
$vcrtFiles = @("msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll", "msvcp140_1.dll", "msvcp140_2.dll", "concrt140.dll")
$vcrtCopied = 0
foreach ($f in $vcrtFiles) {
    $src = Join-Path $VcRuntimeDir $f
    if (Test-Path $src -PathType Leaf) {
        Copy-Item -LiteralPath $src -Destination (Join-Path $vcrtStage $f) -Force
        $vcrtCopied++
        $vi = (Get-Item -LiteralPath $src).VersionInfo
        Write-Host ("vcrt   : {0} {1}" -f $f, $vi.FileVersion)
    }
}
foreach ($must in @("msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll")) {
    if (-not (Test-Path (Join-Path $vcrtStage $must) -PathType Leaf)) {
        throw "VC++ runtime DLL missing in ${VcRuntimeDir}: $must"
    }
}
$vcrtStage = (Resolve-Path $vcrtStage).Path

if (-not (Test-Path $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir | Out-Null
} else {
    if (-not (Test-Path $OutDir -PathType Container)) {
        throw "OutDir exists and is not a directory: $OutDir"
    }
}
$OutDir = (Resolve-Path $OutDir).Path

$makensis = $null
$cmd = Get-Command makensis -ErrorAction SilentlyContinue
if ($cmd) {
    $makensis = $cmd.Source
} else {
    foreach ($p in @("${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:ProgramFiles\NSIS\makensis.exe")) {
        if (Test-Path $p) { $makensis = $p; break }
    }
}
if (-not $makensis) {
    throw "makensis (NSIS 3.x) not found. Install NSIS first."
}

$nsi = Join-Path $PSScriptRoot "tsuzuri.nsi"
# NSIS の相対パス解決は Windows と Linux で癖があるため、入力はすべて絶対パスで渡す。
$defs = @(
    "/DVERSION=$Version",
    "/DVERSIONNUM=$versionNum",
    "/DAPP_EXE=$ExePath",
    "/DTSF_DLL=$TsfDllPath",
    "/DOUTDIR=$OutDir",
    "/DLLAMA_DIR=$LlamaDir",
    "/DMODEL_GGUF=$ModelGguf",
    "/DVCRT_DIR=$vcrtStage",
    "/DMODEL_NAME=$ModelName",
    "/DMODEL_FILE=$(Split-Path -Leaf $ModelGguf)",
    "/DMODEL_SHA256=$($modelSha)",
    "/DSIDECAR_EXTRA_ARGS=$SidecarExtraArgs",
    "/DEXAMPLE_TOML=$(Join-Path $repoRoot 'tsuzuri.example.toml')",
    "/DREADME=$(Join-Path $repoRoot 'README.md')",
    "/DNOTICES=$(Join-Path $PSScriptRoot 'NOTICES.txt')",
    "/DREADME_WINDOWS=$(Join-Path $PSScriptRoot 'README-WINDOWS.md')",
    "/DMODEL_CARD=$(Join-Path $repoRoot 'docs\MODEL_CARD.md')",
    "/DLICENSE_MIT=$(Join-Path $repoRoot 'LICENSE-MIT')",
    "/DLICENSE_APACHE=$(Join-Path $repoRoot 'LICENSE-APACHE')",
    "/DLICENSE_CCBYSA=$(Join-Path $repoRoot 'licenses\CC-BY-SA-4.0.txt')",
    "/DLICENSE_LLAMA=$(Join-Path $repoRoot 'licenses\llama.cpp-MIT.txt')",
    "/DLICENSE_LLVM_OPENMP=$(Join-Path $repoRoot 'licenses\LLVM-OpenMP-Apache-2.0-with-LLVM-exceptions.txt')"
)

Write-Host "makensis: $makensis"
Write-Host "version : $Version ($versionNum)"
Write-Host "llama   : $LlamaDir"
Write-Host "output  : $OutDir"

& $makensis @defs $nsi
if ($LASTEXITCODE -ne 0) {
    throw "makensis failed with exit code $LASTEXITCODE"
}

$setup = Join-Path $OutDir "Tsuzuri-Setup-$Version.exe"
if (-not (Test-Path $setup -PathType Leaf)) {
    throw "Expected installer was not produced: $setup"
}
$info = Get-Item $setup
Write-Host ("Built {0} ({1:N0} bytes)" -f $info.FullName, $info.Length)
