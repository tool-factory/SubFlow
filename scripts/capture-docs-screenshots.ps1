param(
    [string]$OutDir = (Join-Path (Split-Path $PSScriptRoot -Parent) "docs\public\screenshots\v0.1"),
    [string]$FixtureDir = (Join-Path (Split-Path $PSScriptRoot -Parent) "sample-docs-fixture"),
    [string]$Only = "",
    [int]$ExpectedCount = 0,
    [switch]$SkipFixture,
    [switch]$Hidden,
    [int]$Width = 1440,
    [int]$Height = 900
)

$ErrorActionPreference = "Stop"

# Ensure user PATH (cargo, rustup, MinGit) is available
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($userPath) {
    $env:PATH = "$userPath;$env:PATH"
}

$repoRoot = Split-Path $PSScriptRoot -Parent

if (-not [System.IO.Path]::IsPathRooted($OutDir)) {
    $OutDir = Join-Path (Get-Location).Path $OutDir
}
$OutDir = [System.IO.Path]::GetFullPath($OutDir)

if (-not [System.IO.Path]::IsPathRooted($FixtureDir)) {
    $FixtureDir = Join-Path (Get-Location).Path $FixtureDir
}
$FixtureDir = [System.IO.Path]::GetFullPath($FixtureDir)

# 1. Build deterministic docs fixture unless -SkipFixture was passed
if (-not $SkipFixture) {
    $fixtureScript = Join-Path $PSScriptRoot "create-docs-fixture.ps1"
    if (-not (Test-Path $fixtureScript)) {
        throw "Fixture script not found at $fixtureScript"
    }
    Write-Host "Generating deterministic docs fixture at $FixtureDir ..." -ForegroundColor Cyan
    & $fixtureScript -BaseDir $FixtureDir
    if ($LASTEXITCODE -ne 0) {
        throw "create-docs-fixture.ps1 failed with exit code $LASTEXITCODE"
    }
}

$demoRepo = Join-Path $FixtureDir "demo-app"
$conflictRepo = Join-Path $FixtureDir "demo-app-conflict"
if (-not (Test-Path $demoRepo)) {
    throw "Missing demo-app fixture at $demoRepo (re-run without -SkipFixture)"
}
if (-not (Test-Path $conflictRepo)) {
    throw "Missing demo-app-conflict fixture at $conflictRepo (re-run without -SkipFixture)"
}

# 2. Reuse the repository target directory to avoid rebuilding shared dependencies
$env:CARGO_TARGET_DIR = Join-Path $repoRoot "target"
$manifestCargo = Join-Path $repoRoot "tools\doc-shots\Cargo.toml"

$cargoArgs = New-Object System.Collections.Generic.List[string]
$cargoArgs.Add("run")
$cargoArgs.Add("--manifest-path")
$cargoArgs.Add($manifestCargo)
$cargoArgs.Add("--")
$cargoArgs.Add("--repo")
$cargoArgs.Add($demoRepo)
$cargoArgs.Add("--conflict-repo")
$cargoArgs.Add($conflictRepo)
$cargoArgs.Add("--out")
$cargoArgs.Add($OutDir)
$cargoArgs.Add("--width")
$cargoArgs.Add([string]$Width)
$cargoArgs.Add("--height")
$cargoArgs.Add([string]$Height)

if (-not [string]::IsNullOrWhiteSpace($Only)) {
    $cargoArgs.Add("--only")
    $cargoArgs.Add($Only)
}
if ($Hidden) {
    $cargoArgs.Add("--hidden")
}

Write-Host "Running subflow-doc-shots -> $OutDir ..." -ForegroundColor Cyan
& cargo @($cargoArgs.ToArray())
if ($LASTEXITCODE -ne 0) {
    throw "subflow-doc-shots failed with exit code $LASTEXITCODE"
}

# 3. Validate shots-manifest.json and every generated PNG (> 5 KB)
$manifestJsonPath = Join-Path $OutDir "shots-manifest.json"
if (-not (Test-Path $manifestJsonPath)) {
    throw "Expected manifest file not found: $manifestJsonPath"
}

$manifest = Get-Content -Path $manifestJsonPath -Raw | ConvertFrom-Json
if (-not $manifest.shots -or $manifest.shots.Count -eq 0) {
    throw "shots-manifest.json contains 0 shots: $manifestJsonPath"
}

if ([string]::IsNullOrWhiteSpace($Only) -and $ExpectedCount -gt 0 -and $manifest.shots.Count -ne $ExpectedCount) {
    throw "Expected $ExpectedCount shots in full capture run, got $($manifest.shots.Count)"
}

$minBytes = 5120
$totalBytes = [int64]0
foreach ($shot in $manifest.shots) {
    $pngPath = Join-Path $OutDir $shot.file
    if (-not (Test-Path $pngPath)) {
        throw "Manifest references missing PNG: $pngPath"
    }
    $len = (Get-Item $pngPath).Length
    if ($len -le $minBytes) {
        throw "Screenshot too small ($len bytes <= $minBytes bytes): $pngPath"
    }
    $totalBytes += $len
}

$totalMb = [Math]::Round($totalBytes / 1MB, 2)
Write-Host ""
Write-Host "Validated $($manifest.shots.Count) screenshot(s) in $OutDir ($totalMb MB total)." -ForegroundColor Green
Write-Host "Manifest: $manifestJsonPath" -ForegroundColor Cyan
exit 0
