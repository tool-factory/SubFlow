param(
    [string]$BaseDir = (Join-Path (Split-Path $PSScriptRoot -Parent) "sample-docs-fixture")
)

$ErrorActionPreference = "Stop"

# Ensure user PATH (including MinGit) is available
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($userPath) {
    $env:PATH = "$userPath;$env:PATH"
}

# Normalize BaseDir to a canonical absolute path so .gitmodules URLs and worktree paths are deterministic
if (-not [System.IO.Path]::IsPathRooted($BaseDir)) {
    $BaseDir = Join-Path (Get-Location).Path $BaseDir
}
$BaseDir = [System.IO.Path]::GetFullPath($BaseDir)

# Deterministic UTC clock: starts at 2026-11-10T09:00:00Z, advances +2h per commit/merge/tag/stash
$script:DetClock = [DateTimeOffset]::Parse(
    "2026-11-10T09:00:00Z",
    [System.Globalization.CultureInfo]::InvariantCulture
)

function Get-NextDetTimestamp {
    $ts = $script:DetClock.ToUniversalTime().ToString(
        "yyyy-MM-ddTHH:mm:ssZ",
        [System.Globalization.CultureInfo]::InvariantCulture
    )
    $script:DetClock = $script:DetClock.AddHours(2)
    return $ts
}

function Write-Utf8File {
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$Content
    )
    $parent = Split-Path $Path -Parent
    if ($parent -and -not (Test-Path $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $normalized = $Content.Replace("`r`n", "`n")
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $normalized, $utf8NoBom)
}

function Invoke-Git {
    param(
        [Parameter(Mandatory)][string]$Cwd,
        [Parameter(Mandatory)][string[]]$GitArgs,
        [hashtable]$Env = $null,
        [int[]]$ExpectedExitCodes = @(0),
        [switch]$ReturnExitCode
    )

    $savedEnv = @{}
    if ($Env) {
        foreach ($key in $Env.Keys) {
            $savedEnv[$key] = [Environment]::GetEnvironmentVariable($key, "Process")
            [Environment]::SetEnvironmentVariable($key, [string]$Env[$key], "Process")
        }
    }

    Push-Location $Cwd
    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $output = & git -c protocol.file.allow=always -c core.autocrlf=false @GitArgs 2>&1
        $exitCode = $LASTEXITCODE
        if ($ExpectedExitCodes -notcontains $exitCode) {
            throw "git $($GitArgs -join ' ') failed in $Cwd (exit $exitCode, expected $($ExpectedExitCodes -join '/')):`n$($output -join "`n")"
        }
        if ($ReturnExitCode) {
            return $exitCode
        }
    } finally {
        $ErrorActionPreference = $prevPref
        Pop-Location
        if ($Env) {
            foreach ($key in $savedEnv.Keys) {
                [Environment]::SetEnvironmentVariable($key, $savedEnv[$key], "Process")
            }
        }
    }
}

function Get-GitOutput {
    param(
        [Parameter(Mandatory)][string]$Cwd,
        [Parameter(Mandatory)][string[]]$GitArgs
    )

    Push-Location $Cwd
    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $lines = & git -c protocol.file.allow=always @GitArgs
        $exitCode = $LASTEXITCODE
        if ($exitCode -ne 0) {
            throw "git $($GitArgs -join ' ') failed in $Cwd (exit $exitCode)"
        }
        return @($lines)
    } finally {
        $ErrorActionPreference = $prevPref
        Pop-Location
    }
}

function Initialize-RepoConfig {
    param(
        [Parameter(Mandatory)][string]$Repo
    )
    Invoke-Git -Cwd $Repo -GitArgs @("config", "user.name", "Alex Rivera")
    Invoke-Git -Cwd $Repo -GitArgs @("config", "user.email", "alex@subflow.dev")
    Invoke-Git -Cwd $Repo -GitArgs @("config", "protocol.file.allow", "always")
    Invoke-Git -Cwd $Repo -GitArgs @("config", "core.autocrlf", "false")
}

function New-DetCommit {
    param(
        [Parameter(Mandatory)][string]$Repo,
        [Parameter(Mandatory)][string]$Message,
        [string]$Author = "Alex Rivera",
        [string]$Email = "alex@subflow.dev",
        [switch]$StageAll,
        [switch]$Amend,
        [switch]$AllowEmpty
    )

    if ($StageAll) {
        Invoke-Git -Cwd $Repo -GitArgs @("add", "-A")
    }

    $ts = Get-NextDetTimestamp
    $gitArgs = New-Object System.Collections.Generic.List[string]
    $gitArgs.Add("commit")
    if ($Amend) {
        $gitArgs.Add("--amend")
    }
    if ($AllowEmpty) {
        $gitArgs.Add("--allow-empty")
    }
    $gitArgs.Add("-m")
    $gitArgs.Add($Message)

    $envMap = @{
        "GIT_AUTHOR_NAME"     = $Author
        "GIT_AUTHOR_EMAIL"    = $Email
        "GIT_AUTHOR_DATE"     = $ts
        "GIT_COMMITTER_NAME"  = $Author
        "GIT_COMMITTER_EMAIL" = $Email
        "GIT_COMMITTER_DATE"  = $ts
    }
    Invoke-Git -Cwd $Repo -GitArgs $gitArgs.ToArray() -Env $envMap
}

function New-DetMerge {
    param(
        [Parameter(Mandatory)][string]$Repo,
        [Parameter(Mandatory)][string]$Branch,
        [Parameter(Mandatory)][string]$Message,
        [string]$Author = "Alex Rivera",
        [string]$Email = "alex@subflow.dev"
    )

    $ts = Get-NextDetTimestamp
    $envMap = @{
        "GIT_AUTHOR_NAME"     = $Author
        "GIT_AUTHOR_EMAIL"    = $Email
        "GIT_AUTHOR_DATE"     = $ts
        "GIT_COMMITTER_NAME"  = $Author
        "GIT_COMMITTER_EMAIL" = $Email
        "GIT_COMMITTER_DATE"  = $ts
    }
    Invoke-Git -Cwd $Repo -GitArgs @("merge", "--no-ff", $Branch, "-m", $Message) -Env $envMap
}

function New-DetTag {
    param(
        [Parameter(Mandatory)][string]$Repo,
        [Parameter(Mandatory)][string]$TagName,
        [Parameter(Mandatory)][string]$Message,
        [string]$Author = "Alex Rivera",
        [string]$Email = "alex@subflow.dev"
    )

    $ts = Get-NextDetTimestamp
    $envMap = @{
        "GIT_AUTHOR_NAME"     = $Author
        "GIT_AUTHOR_EMAIL"    = $Email
        "GIT_AUTHOR_DATE"     = $ts
        "GIT_COMMITTER_NAME"  = $Author
        "GIT_COMMITTER_EMAIL" = $Email
        "GIT_COMMITTER_DATE"  = $ts
    }
    Invoke-Git -Cwd $Repo -GitArgs @("tag", "-a", $TagName, "-m", $Message) -Env $envMap
}

function New-DetStash {
    param(
        [Parameter(Mandatory)][string]$Repo,
        [Parameter(Mandatory)][string]$Message,
        [string]$Author = "Alex Rivera",
        [string]$Email = "alex@subflow.dev"
    )

    $ts = Get-NextDetTimestamp
    $envMap = @{
        "GIT_AUTHOR_NAME"     = $Author
        "GIT_AUTHOR_EMAIL"    = $Email
        "GIT_AUTHOR_DATE"     = $ts
        "GIT_COMMITTER_NAME"  = $Author
        "GIT_COMMITTER_EMAIL" = $Email
        "GIT_COMMITTER_DATE"  = $ts
    }
    Invoke-Git -Cwd $Repo -GitArgs @("stash", "push", "-m", $Message) -Env $envMap
}

function New-BareOrigin {
    param(
        [Parameter(Mandatory)][string]$OriginsRoot,
        [Parameter(Mandatory)][string]$Name
    )
    $barePath = Join-Path $OriginsRoot "$Name.git"
    New-Item -ItemType Directory -Path $barePath -Force | Out-Null
    Invoke-Git -Cwd $barePath -GitArgs @("init", "--bare", "-b", "main")
    return $barePath
}

function Remove-DirectoryForce {
    param(
        [Parameter(Mandatory)][string]$TargetPath
    )
    if (-not (Test-Path $TargetPath)) {
        return
    }
    Get-ChildItem -Path $TargetPath -Recurse -Force -ErrorAction SilentlyContinue | ForEach-Object {
        if ($_.Attributes -band [System.IO.FileAttributes]::ReadOnly) {
            $_.Attributes = $_.Attributes -bxor [System.IO.FileAttributes]::ReadOnly
        }
    }
    Remove-Item -Recurse -Force $TargetPath
}

# ============================================================================
# 1. Clean & recreate BaseDir idempotently
# ============================================================================
if (Test-Path $BaseDir) {
    Write-Host "Resetting existing docs fixture at $BaseDir ..."
    Remove-DirectoryForce -TargetPath $BaseDir
}

$origins = Join-Path $BaseDir "origins"
$demoApp = Join-Path $BaseDir "demo-app"
$conflictRepo = Join-Path $BaseDir "demo-app-conflict"
$hotfixWorktree = Join-Path $BaseDir "demo-app-hotfix"
$staleWorktree = Join-Path $BaseDir "demo-app-stale-wt"

New-Item -ItemType Directory -Path $origins -Force | Out-Null
New-Item -ItemType Directory -Path $demoApp -Force | Out-Null
New-Item -ItemType Directory -Path $conflictRepo -Force | Out-Null

# ============================================================================
# 2. Seed local bare origin repositories
# ============================================================================
Write-Host "Creating deterministic bare origin repositories..."

$mathOrigin = New-BareOrigin -OriginsRoot $origins -Name "math-kit"
$coreOrigin = New-BareOrigin -OriginsRoot $origins -Name "core"
$uiOrigin = New-BareOrigin -OriginsRoot $origins -Name "ui-kit"
$authOrigin = New-BareOrigin -OriginsRoot $origins -Name "auth"
$analyticsOrigin = New-BareOrigin -OriginsRoot $origins -Name "analytics"
$expOrigin = New-BareOrigin -OriginsRoot $origins -Name "experimental"
$demoOrigin = New-BareOrigin -OriginsRoot $origins -Name "demo-app"

# --- 2a. math-kit origin ---
$seedMath = Join-Path $origins "_seed-math-kit"
New-Item -ItemType Directory -Path $seedMath -Force | Out-Null
Invoke-Git -Cwd $seedMath -GitArgs @("init", "-b", "main")
Initialize-RepoConfig -Repo $seedMath

Write-Utf8File -Path (Join-Path $seedMath "Cargo.toml") -Content @'
[package]
name = "math-kit"
version = "0.2.0"
edition = "2024"
'@
Write-Utf8File -Path (Join-Path $seedMath "src/lib.rs") -Content @'
pub mod vec2;

pub fn clamp_f32(value: f32, min: f32, max: f32) -> f32 {
    value.max(min).min(max)
}

pub fn lerp_f32(start: f32, end: f32, t: f32) -> f32 {
    start + (end - start) * clamp_f32(t, 0.0, 1.0)
}

pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp_f32((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
'@
Write-Utf8File -Path (Join-Path $seedMath "src/vec2.rs") -Content @'
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

pub fn dot_product(a: Vec2, b: Vec2) -> f32 {
    a.x * b.x + a.y * b.y
}
'@
New-DetCommit -Repo $seedMath -Message "Initial math-kit scalar and vector helpers" -StageAll

Write-Utf8File -Path (Join-Path $seedMath "src/vec2.rs") -Content @'
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

pub fn dot_product(a: Vec2, b: Vec2) -> f32 {
    a.x * b.x + a.y * b.y
}

pub fn normalize_vec2(v: Vec2) -> Vec2 {
    let len = (v.x * v.x + v.y * v.y).sqrt();
    if len <= f32::EPSILON {
        Vec2 { x: 0.0, y: 0.0 }
    } else {
        Vec2 { x: v.x / len, y: v.y / len }
    }
}

pub fn bezier_cubic(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
}
'@
New-DetCommit -Repo $seedMath -Message "Add normalize_vec2 and bezier_cubic helpers" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll
New-DetTag -Repo $seedMath -TagName "v0.2.0" -Message "Release math-kit v0.2.0"
Invoke-Git -Cwd $seedMath -GitArgs @("remote", "add", "origin", $mathOrigin)
Invoke-Git -Cwd $seedMath -GitArgs @("push", "-u", "origin", "main", "--tags")
Remove-DirectoryForce -TargetPath $seedMath

# --- 2b. core origin (12 commits, 3 branches, 2 --no-ff merges, 2 authors on src/engine.rs, tags v1.0.0 & v1.1.0, nested vendor/math-kit) ---
$seedCore = Join-Path $origins "_seed-core"
New-Item -ItemType Directory -Path $seedCore -Force | Out-Null
Invoke-Git -Cwd $seedCore -GitArgs @("init", "-b", "main")
Initialize-RepoConfig -Repo $seedCore

Write-Utf8File -Path (Join-Path $seedCore "Cargo.toml") -Content @'
[package]
name = "subflow-core"
version = "1.1.0"
edition = "2024"
'@
Write-Utf8File -Path (Join-Path $seedCore "src/lib.rs") -Content @'
pub mod engine;
'@
Write-Utf8File -Path (Join-Path $seedCore "src/engine.rs") -Content @'
pub struct EngineConfig {
    pub max_lanes: usize,
    pub cache_capacity: usize,
    pub telemetry_enabled: bool,
}

pub struct Engine {
    pub config: EngineConfig,
    pub ticks: u64,
}

pub fn boot_engine(max_lanes: usize) -> Engine {
    Engine {
        config: EngineConfig {
            max_lanes,
            cache_capacity: 256,
            telemetry_enabled: true,
        },
        ticks: 0,
    }
}
'@
# Commit 1 (main)
New-DetCommit -Repo $seedCore -Message "Bootstrap core engine runtime and config" -StageAll

# Commit 2 (main): Add nested submodule vendor/math-kit
Invoke-Git -Cwd $seedCore -GitArgs @("submodule", "add", "-b", "main", $mathOrigin, "vendor/math-kit")
New-DetCommit -Repo $seedCore -Message "Add nested vendor/math-kit submodule"

# Commit 3 (main, Sam Chen): Multi-author lines on src/engine.rs
Write-Utf8File -Path (Join-Path $seedCore "src/engine.rs") -Content @'
pub struct EngineConfig {
    pub max_lanes: usize,
    pub cache_capacity: usize,
    pub telemetry_enabled: bool,
}

pub struct Engine {
    pub config: EngineConfig,
    pub ticks: u64,
}

pub fn boot_engine(max_lanes: usize) -> Engine {
    Engine {
        config: EngineConfig {
            max_lanes,
            cache_capacity: 256,
            telemetry_enabled: true,
        },
        ticks: 0,
    }
}

pub fn schedule_frame(engine: &mut Engine, delta_ms: f32) -> u64 {
    if delta_ms >= 0.0 {
        engine.ticks += 1;
    }
    engine.ticks
}
'@
New-DetCommit -Repo $seedCore -Message "Add frame scheduler tick tracking to engine" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll

# Branch feature/graph-lanes from Commit 3
Invoke-Git -Cwd $seedCore -GitArgs @("checkout", "-b", "feature/graph-lanes")

Write-Utf8File -Path (Join-Path $seedCore "src/graph.rs") -Content @'
pub struct LaneAssignment {
    pub commit_index: usize,
    pub lane: usize,
}

pub fn assign_commit_lanes(parent_counts: &[usize]) -> Vec<LaneAssignment> {
    let mut out = Vec::with_capacity(parent_counts.len());
    let mut active_lane = 0usize;
    for (idx, &parents) in parent_counts.iter().enumerate() {
        out.push(LaneAssignment {
            commit_index: idx,
            lane: active_lane,
        });
        if parents > 1 {
            active_lane = active_lane.saturating_sub(1);
        }
    }
    out
}
'@
Write-Utf8File -Path (Join-Path $seedCore "src/lib.rs") -Content @'
pub mod engine;
pub mod graph;
'@
# Commit 4 (feature/graph-lanes, Alex Rivera)
New-DetCommit -Repo $seedCore -Message "Implement commit graph lane assignment algorithm" -StageAll

Write-Utf8File -Path (Join-Path $seedCore "src/graph.rs") -Content @'
pub struct LaneAssignment {
    pub commit_index: usize,
    pub lane: usize,
}

pub fn assign_commit_lanes(parent_counts: &[usize]) -> Vec<LaneAssignment> {
    let mut out = Vec::with_capacity(parent_counts.len());
    let mut active_lane = 0usize;
    for (idx, &parents) in parent_counts.iter().enumerate() {
        out.push(LaneAssignment {
            commit_index: idx,
            lane: active_lane,
        });
        if parents > 1 {
            active_lane = active_lane.saturating_sub(1);
        }
    }
    out
}

pub fn compute_lane_colors(lane_count: usize) -> Vec<&'static str> {
    const PALETTE: [&str; 6] = [
        "#6E8BFF", "#34D399", "#FBBF24", "#A78BFA", "#22D3EE", "#F87171",
    ];
    (0..lane_count).map(|i| PALETTE[i % PALETTE.len()]).collect()
}
'@
Write-Utf8File -Path (Join-Path $seedCore "src/engine.rs") -Content @'
pub struct EngineConfig {
    pub max_lanes: usize,
    pub cache_capacity: usize,
    pub telemetry_enabled: bool,
}

pub struct Engine {
    pub config: EngineConfig,
    pub ticks: u64,
}

pub fn boot_engine(max_lanes: usize) -> Engine {
    Engine {
        config: EngineConfig {
            max_lanes,
            cache_capacity: 256,
            telemetry_enabled: true,
        },
        ticks: 0,
    }
}

pub fn schedule_frame(engine: &mut Engine, delta_ms: f32) -> u64 {
    if delta_ms >= 0.0 {
        engine.ticks += 1;
    }
    engine.ticks
}

pub fn render_graph_pass(engine: &Engine, parent_counts: &[usize]) -> usize {
    let lanes = crate::graph::assign_commit_lanes(parent_counts);
    lanes.len().min(engine.config.max_lanes)
}
'@
# Commit 5 (feature/graph-lanes, Sam Chen)
New-DetCommit -Repo $seedCore -Message "Add lane color palette and graph render pass" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll

# Advance main in parallel before merging feature/graph-lanes
Invoke-Git -Cwd $seedCore -GitArgs @("checkout", "main")
Write-Utf8File -Path (Join-Path $seedCore "src/diagnostics.rs") -Content @'
pub struct DiagnosticReport {
    pub active_submodules: usize,
    pub warning_count: usize,
}

pub fn collect_diagnostics(active_submodules: usize, warning_count: usize) -> DiagnosticReport {
    DiagnosticReport {
        active_submodules,
        warning_count,
    }
}
'@
# Commit 6 (main, Alex Rivera)
New-DetCommit -Repo $seedCore -Message "Add diagnostics snapshot collector on main" -StageAll

# Commit 7 (main, --no-ff merge #1) + annotated tag v1.0.0
New-DetMerge -Repo $seedCore -Branch "feature/graph-lanes" -Message "Merge branch 'feature/graph-lanes' into main"
Write-Utf8File -Path (Join-Path $seedCore "src/lib.rs") -Content @'
pub mod diagnostics;
pub mod engine;
pub mod graph;
'@
New-DetCommit -Repo $seedCore -Message "Export diagnostics module in core v1.0.0" -StageAll
New-DetTag -Repo $seedCore -TagName "v1.0.0" -Message "Release subflow-core v1.0.0"

# Branch feature/token-cache from v1.0.0
Invoke-Git -Cwd $seedCore -GitArgs @("checkout", "-b", "feature/token-cache")
Write-Utf8File -Path (Join-Path $seedCore "src/cache.rs") -Content @'
use std::collections::HashMap;

pub struct TokenCache {
    entries: HashMap<String, u64>,
}

impl TokenCache {
    pub fn new() -> Self {
        Self { entries: HashMap::new() }
    }
}

pub fn lookup_token(cache: &TokenCache, key: &str) -> Option<u64> {
    cache.entries.get(key).copied()
}

pub fn evict_expired_tokens(cache: &mut TokenCache, cutoff_epoch: u64) -> usize {
    let before = cache.entries.len();
    cache.entries.retain(|_, &mut exp| exp > cutoff_epoch);
    before - cache.entries.len()
}
'@
# Commit 9 (feature/token-cache, Sam Chen)
New-DetCommit -Repo $seedCore -Message "Implement bounded token cache with expiry eviction" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll

Write-Utf8File -Path (Join-Path $seedCore "src/lib.rs") -Content @'
pub mod cache;
pub mod diagnostics;
pub mod engine;
pub mod graph;
'@
Write-Utf8File -Path (Join-Path $seedCore "src/engine.rs") -Content @'
pub struct EngineConfig {
    pub max_lanes: usize,
    pub cache_capacity: usize,
    pub telemetry_enabled: bool,
}

pub struct Engine {
    pub config: EngineConfig,
    pub ticks: u64,
}

pub fn boot_engine(max_lanes: usize) -> Engine {
    Engine {
        config: EngineConfig {
            max_lanes,
            cache_capacity: 512,
            telemetry_enabled: true,
        },
        ticks: 0,
    }
}

pub fn schedule_frame(engine: &mut Engine, delta_ms: f32) -> u64 {
    if delta_ms >= 0.0 {
        engine.ticks += 1;
    }
    engine.ticks
}

pub fn render_graph_pass(engine: &Engine, parent_counts: &[usize]) -> usize {
    let lanes = crate::graph::assign_commit_lanes(parent_counts);
    lanes.len().min(engine.config.max_lanes)
}

pub fn warm_token_cache(engine: &Engine) -> usize {
    engine.config.cache_capacity / 2
}
'@
# Commit 10 (feature/token-cache, Alex Rivera)
New-DetCommit -Repo $seedCore -Message "Wire token cache warmup into core engine" -StageAll

# Advance main in parallel before merging feature/token-cache
Invoke-Git -Cwd $seedCore -GitArgs @("checkout", "main")
Write-Utf8File -Path (Join-Path $seedCore "src/diagnostics.rs") -Content @'
pub struct DiagnosticReport {
    pub active_submodules: usize,
    pub warning_count: usize,
    pub error_count: usize,
}

pub fn collect_diagnostics(
    active_submodules: usize,
    warning_count: usize,
    error_count: usize,
) -> DiagnosticReport {
    DiagnosticReport {
        active_submodules,
        warning_count,
        error_count,
    }
}
'@
# Commit 11 (main, Sam Chen)
New-DetCommit -Repo $seedCore -Message "Track error_count in diagnostic reports" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll

# Commit 12 (main, --no-ff merge #2) + annotated tag v1.1.0
New-DetMerge -Repo $seedCore -Branch "feature/token-cache" -Message "Merge branch 'feature/token-cache' into main"
New-DetTag -Repo $seedCore -TagName "v1.1.0" -Message "Release subflow-core v1.1.0"

# Commit 13 (main, Sam Chen): Post-v1.1.0 telemetry helper on src/engine.rs
Write-Utf8File -Path (Join-Path $seedCore "src/engine.rs") -Content @'
pub struct EngineConfig {
    pub max_lanes: usize,
    pub cache_capacity: usize,
    pub telemetry_enabled: bool,
}

pub struct Engine {
    pub config: EngineConfig,
    pub ticks: u64,
}

pub fn boot_engine(max_lanes: usize) -> Engine {
    Engine {
        config: EngineConfig {
            max_lanes,
            cache_capacity: 512,
            telemetry_enabled: true,
        },
        ticks: 0,
    }
}

pub fn schedule_frame(engine: &mut Engine, delta_ms: f32) -> u64 {
    if delta_ms >= 0.0 {
        engine.ticks += 1;
    }
    engine.ticks
}

pub fn render_graph_pass(engine: &Engine, parent_counts: &[usize]) -> usize {
    let lanes = crate::graph::assign_commit_lanes(parent_counts);
    lanes.len().min(engine.config.max_lanes)
}

pub fn warm_token_cache(engine: &Engine) -> usize {
    engine.config.cache_capacity / 2
}

pub fn snapshot_metrics(engine: &Engine) -> (u64, usize) {
    (engine.ticks, engine.config.max_lanes)
}

pub fn shutdown_engine(engine: &mut Engine) {
    engine.ticks = 0;
}
'@
New-DetCommit -Repo $seedCore -Message "Add snapshot_metrics and shutdown_engine helpers" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll

Invoke-Git -Cwd $seedCore -GitArgs @("remote", "add", "origin", $coreOrigin)
Invoke-Git -Cwd $seedCore -GitArgs @("push", "-u", "origin", "main", "feature/graph-lanes", "feature/token-cache", "--tags")
Remove-DirectoryForce -TargetPath $seedCore

# --- 2c. ui-kit origin ---
$seedUi = Join-Path $origins "_seed-ui-kit"
New-Item -ItemType Directory -Path $seedUi -Force | Out-Null
Invoke-Git -Cwd $seedUi -GitArgs @("init", "-b", "main")
Initialize-RepoConfig -Repo $seedUi

Write-Utf8File -Path (Join-Path $seedUi "Cargo.toml") -Content @'
[package]
name = "ui-kit"
version = "1.0.0"
edition = "2024"
'@
Write-Utf8File -Path (Join-Path $seedUi "src/lib.rs") -Content @'
pub mod button;
pub mod theme;
'@
Write-Utf8File -Path (Join-Path $seedUi "src/theme.rs") -Content @'
pub struct Palette {
    pub bg_base: &'static str,
    pub bg_surface: &'static str,
    pub accent_primary: &'static str,
    pub badge_padding_x: f32,
}

pub fn obsidian_palette() -> Palette {
    Palette {
        bg_base: "#0B0D11",
        bg_surface: "#11141B",
        accent_primary: "#6E8BFF",
        badge_padding_x: 8.0,
    }
}
'@
Write-Utf8File -Path (Join-Path $seedUi "src/button.rs") -Content @'
pub const DEFAULT_BUTTON_RADIUS: f32 = 4.0;
pub const DEFAULT_BUTTON_HEIGHT: f32 = 28.0;
pub const FOCUS_RING_WIDTH: f32 = 1.0;

#[derive(Debug, Clone)]
pub struct ButtonStyle {
    pub radius: f32,
    pub height: f32,
    pub focus_ring: f32,
    pub uppercase: bool,
}

impl Default for ButtonStyle {
    fn default() -> Self {
        Self {
            radius: DEFAULT_BUTTON_RADIUS,
            height: DEFAULT_BUTTON_HEIGHT,
            focus_ring: FOCUS_RING_WIDTH,
            uppercase: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Button {
    pub label: String,
    pub accent: bool,
    pub disabled: bool,
    pub style: ButtonStyle,
}

pub fn primary_button(label: &str) -> Button {
    Button {
        label: label.trim().to_string(),
        accent: true,
        disabled: false,
        style: ButtonStyle::default(),
    }
}

pub fn secondary_button(label: &str) -> Button {
    Button {
        label: label.trim().to_string(),
        accent: false,
        disabled: false,
        style: ButtonStyle::default(),
    }
}

pub fn compute_button_padding(compact: bool) -> (f32, f32) {
    if compact {
        (8.0, 4.0)
    } else {
        (14.0, 6.0)
    }
}

pub fn render_button_label(button: &Button) -> String {
    if button.disabled {
        format!("[disabled] {}", button.label)
    } else if button.style.uppercase {
        button.label.to_uppercase()
    } else {
        button.label.clone()
    }
}
'@
New-DetCommit -Repo $seedUi -Message "Initial ui-kit theme tokens and button primitives" -StageAll

Write-Utf8File -Path (Join-Path $seedUi "src/theme.rs") -Content @'
pub struct Palette {
    pub bg_base: &'static str,
    pub bg_surface: &'static str,
    pub accent_primary: &'static str,
    pub badge_padding_x: f32,
}

pub fn obsidian_palette() -> Palette {
    Palette {
        bg_base: "#0B0D11",
        bg_surface: "#11141B",
        accent_primary: "#6E8BFF",
        badge_padding_x: 8.0,
    }
}

pub fn crisp_light_palette() -> Palette {
    Palette {
        bg_base: "#F8FAFC",
        bg_surface: "#FFFFFF",
        accent_primary: "#3B5BDB",
        badge_padding_x: 8.0,
    }
}
'@
New-DetCommit -Repo $seedUi -Message "Add crisp_light_palette theme tokens" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll
New-DetTag -Repo $seedUi -TagName "v1.0.0" -Message "Release ui-kit v1.0.0"
Invoke-Git -Cwd $seedUi -GitArgs @("remote", "add", "origin", $uiOrigin)
Invoke-Git -Cwd $seedUi -GitArgs @("push", "-u", "origin", "main", "--tags")
Remove-DirectoryForce -TargetPath $seedUi

# --- 2d. auth origin ---
$seedAuth = Join-Path $origins "_seed-auth"
New-Item -ItemType Directory -Path $seedAuth -Force | Out-Null
Invoke-Git -Cwd $seedAuth -GitArgs @("init", "-b", "main")
Initialize-RepoConfig -Repo $seedAuth

Write-Utf8File -Path (Join-Path $seedAuth "Cargo.toml") -Content @'
[package]
name = "auth"
version = "1.0.0"
edition = "2024"
'@
Write-Utf8File -Path (Join-Path $seedAuth "src/lib.rs") -Content @'
pub mod token;
'@
Write-Utf8File -Path (Join-Path $seedAuth "src/token.rs") -Content @'
pub struct Claims {
    pub subject: String,
    pub expires_at: u64,
}

pub fn verify_token(raw: &str) -> bool {
    raw.starts_with("sf_live_") && raw.len() >= 16
}

pub fn parse_claims(raw: &str) -> Option<Claims> {
    if !verify_token(raw) {
        return None;
    }
    Some(Claims {
        subject: raw.to_string(),
        expires_at: 3600,
    })
}
'@
New-DetCommit -Repo $seedAuth -Message "Initial auth token verification helpers" -StageAll

Write-Utf8File -Path (Join-Path $seedAuth "src/lib.rs") -Content @'
pub mod session;
pub mod token;
'@
Write-Utf8File -Path (Join-Path $seedAuth "src/session.rs") -Content @'
pub struct Session {
    pub id: String,
    pub active: bool,
}

pub fn create_session(user_id: &str) -> Session {
    Session {
        id: format!("sess_{user_id}"),
        active: true,
    }
}

pub fn revoke_session(session: &mut Session) {
    session.active = false;
}
'@
New-DetCommit -Repo $seedAuth -Message "Add session lifecycle management helpers" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll
New-DetTag -Repo $seedAuth -TagName "v1.0.0" -Message "Release auth v1.0.0"
Invoke-Git -Cwd $seedAuth -GitArgs @("remote", "add", "origin", $authOrigin)
Invoke-Git -Cwd $seedAuth -GitArgs @("push", "-u", "origin", "main", "--tags")
Remove-DirectoryForce -TargetPath $seedAuth

# --- 2e. analytics origin ---
$seedAna = Join-Path $origins "_seed-analytics"
New-Item -ItemType Directory -Path $seedAna -Force | Out-Null
Invoke-Git -Cwd $seedAna -GitArgs @("init", "-b", "main")
Initialize-RepoConfig -Repo $seedAna

Write-Utf8File -Path (Join-Path $seedAna "Cargo.toml") -Content @'
[package]
name = "analytics"
version = "0.9.0"
edition = "2024"
'@
Write-Utf8File -Path (Join-Path $seedAna "src/lib.rs") -Content @'
pub mod events;
'@
Write-Utf8File -Path (Join-Path $seedAna "src/events.rs") -Content @'
pub fn track_event(name: &str, category: &str) -> String {
    format!("{category}:{name}")
}

pub fn emit_timing(metric: &str, elapsed_ms: u64) -> String {
    format!("{metric}={elapsed_ms}ms")
}
'@
New-DetCommit -Repo $seedAna -Message "Initial analytics event and timing collectors" -StageAll
New-DetTag -Repo $seedAna -TagName "v0.9.0" -Message "Release analytics v0.9.0"

Write-Utf8File -Path (Join-Path $seedAna "src/events.rs") -Content @'
pub fn track_event(name: &str, category: &str) -> String {
    format!("{category}:{name}")
}

pub fn emit_timing(metric: &str, elapsed_ms: u64) -> String {
    format!("{metric}={elapsed_ms}ms")
}

pub fn flush_batch(events: &[String]) -> usize {
    events.len()
}

pub fn configure_sampler(rate: f32) -> f32 {
    rate.clamp(0.0, 1.0)
}
'@
New-DetCommit -Repo $seedAna -Message "Add batch flusher and sampling rate config" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll
Invoke-Git -Cwd $seedAna -GitArgs @("remote", "add", "origin", $analyticsOrigin)
Invoke-Git -Cwd $seedAna -GitArgs @("push", "-u", "origin", "main", "--tags")
Remove-DirectoryForce -TargetPath $seedAna

# --- 2f. experimental origin ---
$seedExp = Join-Path $origins "_seed-experimental"
New-Item -ItemType Directory -Path $seedExp -Force | Out-Null
Invoke-Git -Cwd $seedExp -GitArgs @("init", "-b", "main")
Initialize-RepoConfig -Repo $seedExp

Write-Utf8File -Path (Join-Path $seedExp "Cargo.toml") -Content @'
[package]
name = "experimental"
version = "0.1.0"
edition = "2024"
'@
Write-Utf8File -Path (Join-Path $seedExp "src/lab.rs") -Content @'
pub const ENABLED: bool = false;

pub fn is_experiment_enabled(flag: &str) -> bool {
    ENABLED && !flag.is_empty()
}
'@
New-DetCommit -Repo $seedExp -Message "Initial experimental sandbox module" -StageAll
Invoke-Git -Cwd $seedExp -GitArgs @("remote", "add", "origin", $expOrigin)
Invoke-Git -Cwd $seedExp -GitArgs @("push", "-u", "origin", "main")
Remove-DirectoryForce -TargetPath $seedExp

# ============================================================================
# 3. Build root repository: demo-app
# ============================================================================
Write-Host "Creating deterministic root repository demo-app..."
Invoke-Git -Cwd $demoApp -GitArgs @("init", "-b", "main")
Initialize-RepoConfig -Repo $demoApp

Write-Utf8File -Path (Join-Path $demoApp ".gitignore") -Content @'
/target
.env
.env.local
'@
Write-Utf8File -Path (Join-Path $demoApp "Cargo.toml") -Content @'
[package]
name = "demo-app"
version = "2.0.0-rc1"
edition = "2024"
'@
Write-Utf8File -Path (Join-Path $demoApp "README.md") -Content @'
# SubFlow Demo App

Deterministic multi-submodule workspace fixture for SubFlow documentation screenshots.

## Submodules
- `libs/core` (multi-branch graph, 2 merges, tags v1.0.0/v1.1.0, nested `vendor/math-kit`)
- `libs/ui-kit` (2 stashes, staged theme diff, 3-hunk unstaged button diff, untracked badge)
- `libs/auth` (unpushed local commit ahead of parent gitlink + tag v1.0.0)
- `libs/analytics` (detached HEAD, `feature/metrics-v2`, parent `.git/config` URL mismatch)
- `libs/experimental` (registered in `.gitmodules`, uninitialized)
'@
Write-Utf8File -Path (Join-Path $demoApp "src/config.rs") -Content @'
pub struct AppConfig {
    pub auth_timeout_ms: u64,
    pub max_workers: usize,
    pub telemetry_enabled: bool,
}

pub fn default_timeout_ms() -> u64 {
    3000
}

pub fn load_app_config() -> AppConfig {
    AppConfig {
        auth_timeout_ms: default_timeout_ms(),
        max_workers: 8,
        telemetry_enabled: false,
    }
}
'@
Write-Utf8File -Path (Join-Path $demoApp "src/main.rs") -Content @'
pub mod config;

pub fn bootstrap_app() -> config::AppConfig {
    config::load_app_config()
}

pub fn run_event_loop(max_workers: usize) -> usize {
    max_workers.max(1)
}

fn main() {
    let cfg = bootstrap_app();
    let _workers = run_event_loop(cfg.max_workers);
}
'@
New-DetCommit -Repo $demoApp -Message "Initial commit for demo-app workspace" -StageAll

# Add all 5 direct submodules
Write-Host "Adding submodules to demo-app..."
Invoke-Git -Cwd $demoApp -GitArgs @("submodule", "add", "-b", "main", $coreOrigin, "libs/core")
Invoke-Git -Cwd $demoApp -GitArgs @("submodule", "add", "-b", "main", $uiOrigin, "libs/ui-kit")
Invoke-Git -Cwd $demoApp -GitArgs @("submodule", "add", "-b", "main", $authOrigin, "libs/auth")
Invoke-Git -Cwd $demoApp -GitArgs @("submodule", "add", "-b", "main", $analyticsOrigin, "libs/analytics")
Invoke-Git -Cwd $demoApp -GitArgs @("submodule", "add", "-b", "main", $expOrigin, "libs/experimental")

$coreDir = Join-Path $demoApp "libs/core"
$uiDir = Join-Path $demoApp "libs/ui-kit"
$authDir = Join-Path $demoApp "libs/auth"
$anaDir = Join-Path $demoApp "libs/analytics"
$expDir = Join-Path $demoApp "libs/experimental"

foreach ($dir in @($coreDir, $uiDir, $authDir, $anaDir, $expDir)) {
    Initialize-RepoConfig -Repo $dir
}

# Pin submodules to earlier commits for demo-app v1.0.0 so v1.0.0..v2.0.0-rc1 shows real pointer advances
Invoke-Git -Cwd $coreDir -GitArgs @("checkout", "v1.0.0")
Invoke-Git -Cwd $uiDir -GitArgs @("checkout", "HEAD~1")
Invoke-Git -Cwd $authDir -GitArgs @("checkout", "HEAD~1")
Invoke-Git -Cwd $anaDir -GitArgs @("checkout", "HEAD~1")

Invoke-Git -Cwd $demoApp -GitArgs @("add", ".gitmodules", "libs/core", "libs/ui-kit", "libs/auth", "libs/analytics", "libs/experimental")
New-DetCommit -Repo $demoApp -Message "Add workspace submodules at v1.0 baseline"

Write-Utf8File -Path (Join-Path $demoApp "src/router.rs") -Content @'
pub fn resolve_workspace_route(tab: &str) -> &'static str {
    match tab {
        "changes" => "/workspace/changes",
        "history" => "/workspace/history",
        "sync" => "/workspace/sync",
        "health" => "/workspace/health",
        _ => "/workspace/overview",
    }
}

pub fn dispatch_command(cmd: &str) -> bool {
    !cmd.trim().is_empty()
}
'@
Write-Utf8File -Path (Join-Path $demoApp "src/main.rs") -Content @'
pub mod config;
pub mod router;

pub fn bootstrap_app() -> config::AppConfig {
    config::load_app_config()
}

pub fn run_event_loop(max_workers: usize) -> usize {
    let _route = router::resolve_workspace_route("overview");
    max_workers.max(1)
}

fn main() {
    let cfg = bootstrap_app();
    let _workers = run_event_loop(cfg.max_workers);
}
'@
New-DetCommit -Repo $demoApp -Message "Add workspace command router and route resolver" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll
New-DetTag -Repo $demoApp -TagName "v1.0.0" -Message "Release demo-app v1.0.0"
Invoke-Git -Cwd $demoApp -GitArgs @("branch", "release/v1.0")

# Advance submodules to their main tips and initialize nested libs/core/vendor/math-kit
Invoke-Git -Cwd $coreDir -GitArgs @("checkout", "main")
Invoke-Git -Cwd $coreDir -GitArgs @("submodule", "update", "--init", "--recursive")
Invoke-Git -Cwd $uiDir -GitArgs @("checkout", "main")
Invoke-Git -Cwd $authDir -GitArgs @("checkout", "main")
Invoke-Git -Cwd $anaDir -GitArgs @("checkout", "main")

$mathDir = Join-Path $demoApp "libs/core/vendor/math-kit"
Initialize-RepoConfig -Repo $mathDir
Invoke-Git -Cwd $mathDir -GitArgs @("checkout", "main")

Write-Utf8File -Path (Join-Path $demoApp "src/config.rs") -Content @'
pub struct AppConfig {
    pub auth_timeout_ms: u64,
    pub max_workers: usize,
    pub telemetry_enabled: bool,
}

pub fn default_timeout_ms() -> u64 {
    4000
}

pub fn load_app_config() -> AppConfig {
    AppConfig {
        auth_timeout_ms: default_timeout_ms(),
        max_workers: 12,
        telemetry_enabled: true,
    }
}
'@
Invoke-Git -Cwd $demoApp -GitArgs @("add", "src/config.rs", "libs/core", "libs/ui-kit", "libs/auth", "libs/analytics")
New-DetCommit -Repo $demoApp -Message "Advance submodule pointers and enable telemetry defaults"

# Create deterministic reflog history (checkout, amend, reset)
Write-Host "Populating reflog entries (checkout, amend, reset) on demo-app..."
Invoke-Git -Cwd $demoApp -GitArgs @("checkout", "-b", "feature/telemetry-probe")
Write-Utf8File -Path (Join-Path $demoApp "src/router.rs") -Content @'
pub fn resolve_workspace_route(tab: &str) -> &'static str {
    match tab {
        "changes" => "/workspace/changes",
        "history" => "/workspace/history",
        "sync" => "/workspace/sync",
        "health" => "/workspace/health",
        "probe" => "/workspace/telemetry-probe",
        _ => "/workspace/overview",
    }
}

pub fn dispatch_command(cmd: &str) -> bool {
    !cmd.trim().is_empty()
}
'@
New-DetCommit -Repo $demoApp -Message "WIP: add telemetry probe route" -StageAll
Write-Utf8File -Path (Join-Path $demoApp "src/router.rs") -Content @'
pub fn resolve_workspace_route(tab: &str) -> &'static str {
    match tab {
        "changes" => "/workspace/changes",
        "history" => "/workspace/history",
        "sync" => "/workspace/sync",
        "health" => "/workspace/health",
        "probe" => "/workspace/telemetry-probe-v2",
        _ => "/workspace/overview",
    }
}

pub fn dispatch_command(cmd: &str) -> bool {
    !cmd.trim().is_empty()
}
'@
New-DetCommit -Repo $demoApp -Message "WIP: refine telemetry probe route header" -StageAll -Amend

Invoke-Git -Cwd $demoApp -GitArgs @("checkout", "main")
Write-Utf8File -Path (Join-Path $demoApp "README.md") -Content @'
# SubFlow Demo App (v2.0.0-rc1)

Deterministic multi-submodule workspace fixture for SubFlow documentation screenshots.

## Submodules
- `libs/core` (multi-branch graph, 2 merges, tags v1.0.0/v1.1.0, nested `vendor/math-kit`)
- `libs/ui-kit` (2 stashes, staged theme diff, 3-hunk unstaged button diff, untracked badge)
- `libs/auth` (unpushed local commit ahead of parent gitlink + tag v1.0.0)
- `libs/analytics` (detached HEAD, `feature/metrics-v2`, parent `.git/config` URL mismatch)
- `libs/experimental` (registered in `.gitmodules`, uninitialized)
'@
New-DetCommit -Repo $demoApp -Message "Prepare v2.0.0-rc1 release notes" -StageAll
Write-Utf8File -Path (Join-Path $demoApp "README.md") -Content @'
# SubFlow Demo App (v2.0.0-rc1)

Deterministic multi-submodule workspace fixture for SubFlow documentation screenshots.

## Release Highlights
- Upgraded `libs/core`, `libs/ui-kit`, `libs/auth`, and `libs/analytics` pointers since `v1.0.0`.
- Added worktree isolation, health diagnostics, and cross-submodule search coverage.

## Submodules
- `libs/core` (multi-branch graph, 2 merges, tags v1.0.0/v1.1.0, nested `vendor/math-kit`)
- `libs/ui-kit` (2 stashes, staged theme diff, 3-hunk unstaged button diff, untracked badge)
- `libs/auth` (unpushed local commit ahead of parent gitlink + tag v1.0.0)
- `libs/analytics` (detached HEAD, `feature/metrics-v2`, parent `.git/config` URL mismatch)
- `libs/experimental` (registered in `.gitmodules`, uninitialized)
'@
New-DetCommit -Repo $demoApp -Message "Prepare v2.0.0-rc1 release candidate" -StageAll -Amend

# Temporary commit followed by reset --hard HEAD~1 so reflog includes a reset entry
Write-Utf8File -Path (Join-Path $demoApp "src/config.rs") -Content @'
pub struct AppConfig {
    pub auth_timeout_ms: u64,
    pub max_workers: usize,
    pub telemetry_enabled: bool,
}

pub fn default_timeout_ms() -> u64 {
    9999
}

pub fn load_app_config() -> AppConfig {
    AppConfig {
        auth_timeout_ms: default_timeout_ms(),
        max_workers: 12,
        telemetry_enabled: true,
    }
}
'@
New-DetCommit -Repo $demoApp -Message "WIP: temporary diagnostic timeout override" -StageAll
Invoke-Git -Cwd $demoApp -GitArgs @("reset", "--hard", "HEAD~1")

New-DetTag -Repo $demoApp -TagName "v2.0.0-rc1" -Message "Release candidate demo-app v2.0.0-rc1"

# Push demo-app to local bare origin so root has a configured remote for cascade & sync checks
Invoke-Git -Cwd $demoApp -GitArgs @("remote", "add", "origin", $demoOrigin)
Invoke-Git -Cwd $demoApp -GitArgs @("push", "-u", "origin", "main", "release/v1.0", "feature/telemetry-probe", "--tags")

# ============================================================================
# 4. Populate live showcase states across submodules & root worktrees
# ============================================================================
Write-Host "Configuring submodule showcase states..."

# 4a. libs/core: expose local tracking branches for commit graph & branches panel
Invoke-Git -Cwd $coreDir -GitArgs @("branch", "--track", "feature/graph-lanes", "origin/feature/graph-lanes")
Invoke-Git -Cwd $coreDir -GitArgs @("branch", "--track", "feature/token-cache", "origin/feature/token-cache")

# 4b. libs/core/vendor/math-kit (depth 2): 1 local commit ahead for depth-2 -> depth-1 -> depth-0 Bottom-Up Cascade
Write-Utf8File -Path (Join-Path $mathDir "src/lib.rs") -Content @'
pub mod vec2;

pub fn clamp_f32(value: f32, min: f32, max: f32) -> f32 {
    value.max(min).min(max)
}

pub fn lerp_f32(start: f32, end: f32, t: f32) -> f32 {
    start + (end - start) * clamp_f32(t, 0.0, 1.0)
}

pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp_f32((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn remap_range(value: f32, in_min: f32, in_max: f32, out_min: f32, out_max: f32) -> f32 {
    let t = (value - in_min) / (in_max - in_min);
    lerp_f32(out_min, out_max, t)
}
'@
New-DetCommit -Repo $mathDir -Message "Add remap_range interpolation helper" -StageAll

# 4c. libs/ui-kit: 2 stashes, 1 staged file (src/theme.rs), 1 3-hunk modified file (src/button.rs), 1 untracked file (src/badge.rs)
# Push stash@{1} first (LIFO stack -> becomes stash@{1} after second stash)
Write-Utf8File -Path (Join-Path $uiDir "src/theme.rs") -Content @'
pub struct Palette {
    pub bg_base: &'static str,
    pub bg_surface: &'static str,
    pub accent_primary: &'static str,
    pub badge_padding_x: f32,
}

pub fn obsidian_palette() -> Palette {
    Palette {
        bg_base: "#0B0D11",
        bg_surface: "#11141B",
        accent_primary: "#6E8BFF",
        badge_padding_x: 5.0,
    }
}

pub fn crisp_light_palette() -> Palette {
    Palette {
        bg_base: "#F8FAFC",
        bg_surface: "#FFFFFF",
        accent_primary: "#3B5BDB",
        badge_padding_x: 5.0,
    }
}
'@
New-DetStash -Repo $uiDir -Message "Experiment: compact badge padding"

# Push stash@{0} second
Write-Utf8File -Path (Join-Path $uiDir "src/button.rs") -Content @'
pub const DEFAULT_BUTTON_RADIUS: f32 = 4.0;
pub const DEFAULT_BUTTON_HEIGHT: f32 = 28.0;
pub const FOCUS_RING_WIDTH: f32 = 2.0;

#[derive(Debug, Clone)]
pub struct ButtonStyle {
    pub radius: f32,
    pub height: f32,
    pub focus_ring: f32,
    pub uppercase: bool,
}

impl Default for ButtonStyle {
    fn default() -> Self {
        Self {
            radius: DEFAULT_BUTTON_RADIUS,
            height: DEFAULT_BUTTON_HEIGHT,
            focus_ring: FOCUS_RING_WIDTH,
            uppercase: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Button {
    pub label: String,
    pub accent: bool,
    pub disabled: bool,
    pub style: ButtonStyle,
}

pub fn primary_button(label: &str) -> Button {
    Button {
        label: label.trim().to_string(),
        accent: true,
        disabled: false,
        style: ButtonStyle::default(),
    }
}

pub fn secondary_button(label: &str) -> Button {
    Button {
        label: label.trim().to_string(),
        accent: false,
        disabled: false,
        style: ButtonStyle::default(),
    }
}

pub fn compute_button_padding(compact: bool) -> (f32, f32) {
    if compact {
        (8.0, 4.0)
    } else {
        (14.0, 6.0)
    }
}

pub fn render_button_label(button: &Button) -> String {
    if button.disabled {
        format!("[disabled] {}", button.label)
    } else if button.style.uppercase {
        button.label.to_uppercase()
    } else {
        button.label.clone()
    }
}
'@
New-DetStash -Repo $uiDir -Message "WIP: refactor button focus ring"

# Staged file: src/theme.rs
Write-Utf8File -Path (Join-Path $uiDir "src/theme.rs") -Content @'
pub struct Palette {
    pub bg_base: &'static str,
    pub bg_surface: &'static str,
    pub accent_primary: &'static str,
    pub badge_padding_x: f32,
}

pub fn obsidian_palette() -> Palette {
    Palette {
        bg_base: "#0B0D11",
        bg_surface: "#11141B",
        accent_primary: "#7C96FF",
        badge_padding_x: 7.0,
    }
}

pub fn crisp_light_palette() -> Palette {
    Palette {
        bg_base: "#F8FAFC",
        bg_surface: "#FFFFFF",
        accent_primary: "#3651D1",
        badge_padding_x: 7.0,
    }
}

pub fn contrast_ratio(l1: f32, l2: f32) -> f32 {
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}
'@
Invoke-Git -Cwd $uiDir -GitArgs @("add", "src/theme.rs")

# Multi-hunk unstaged file: src/button.rs (3 well-separated addition/deletion hunks)
Write-Utf8File -Path (Join-Path $uiDir "src/button.rs") -Content @'
pub const DEFAULT_BUTTON_RADIUS: f32 = 6.0;
pub const DEFAULT_BUTTON_HEIGHT: f32 = 30.0;
pub const FOCUS_RING_WIDTH: f32 = 2.0;

#[derive(Debug, Clone)]
pub struct ButtonStyle {
    pub radius: f32,
    pub height: f32,
    pub focus_ring: f32,
    pub uppercase: bool,
}

impl Default for ButtonStyle {
    fn default() -> Self {
        Self {
            radius: DEFAULT_BUTTON_RADIUS,
            height: DEFAULT_BUTTON_HEIGHT,
            focus_ring: FOCUS_RING_WIDTH,
            uppercase: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Button {
    pub label: String,
    pub accent: bool,
    pub disabled: bool,
    pub style: ButtonStyle,
}

pub fn primary_button(label: &str) -> Button {
    let clean_label = label.trim().to_string();
    Button {
        label: clean_label,
        accent: true,
        disabled: false,
        style: ButtonStyle::default(),
    }
}

pub fn secondary_button(label: &str) -> Button {
    Button {
        label: label.trim().to_string(),
        accent: false,
        disabled: false,
        style: ButtonStyle::default(),
    }
}

pub fn compute_button_padding(compact: bool) -> (f32, f32) {
    if compact {
        (8.0, 4.0)
    } else {
        (14.0, 6.0)
    }
}

pub fn render_button_label(button: &Button) -> String {
    if button.disabled {
        format!("(disabled) {}", button.label)
    } else if button.style.uppercase {
        button.label.to_ascii_uppercase()
    } else {
        button.label.trim().to_string()
    }
}
'@

# Untracked file: src/badge.rs
Write-Utf8File -Path (Join-Path $uiDir "src/badge.rs") -Content @'
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Success,
    Warning,
    Danger,
}

pub struct Badge {
    pub text: String,
    pub tone: BadgeTone,
}

pub fn badge_tone_color(tone: BadgeTone) -> &'static str {
    match tone {
        BadgeTone::Neutral => "#94A3B8",
        BadgeTone::Success => "#34D399",
        BadgeTone::Warning => "#FBBF24",
        BadgeTone::Danger => "#F87171",
    }
}

pub fn render_badge(text: &str, tone: BadgeTone) -> Badge {
    Badge {
        text: text.trim().to_string(),
        tone,
    }
}
'@

# 4d. libs/auth: 1 unpushed local commit ahead of parent gitlink (Pointer Drift + Unpushed Commit Error)
Write-Utf8File -Path (Join-Path $authDir "src/token.rs") -Content @'
pub struct Claims {
    pub subject: String,
    pub expires_at: u64,
}

pub fn verify_token(raw: &str) -> bool {
    raw.starts_with("sf_live_") && raw.len() >= 16
}

pub fn parse_claims(raw: &str) -> Option<Claims> {
    if !verify_token(raw) {
        return None;
    }
    Some(Claims {
        subject: raw.to_string(),
        expires_at: 3600,
    })
}

pub fn refresh_token(raw: &str) -> String {
    format!("{raw}_refreshed")
}

pub fn rotate_signing_key(key_id: u32) -> String {
    format!("sf_key_v{}", key_id + 1)
}
'@
New-DetCommit -Repo $authDir -Message "Add refresh_token and signing key rotation" -StageAll

# 4e. libs/analytics: Detached HEAD + feature/metrics-v2 branch + parent .git/config URL mismatch
Invoke-Git -Cwd $anaDir -GitArgs @("checkout", "-b", "feature/metrics-v2")
Write-Utf8File -Path (Join-Path $anaDir "src/events.rs") -Content @'
pub fn track_event(name: &str, category: &str) -> String {
    format!("{category}:{name}")
}

pub fn emit_timing(metric: &str, elapsed_ms: u64) -> String {
    format!("{metric}={elapsed_ms}ms")
}

pub fn flush_batch(events: &[String]) -> usize {
    events.len()
}

pub fn configure_sampler(rate: f32) -> f32 {
    rate.clamp(0.0, 1.0)
}

pub fn record_histogram(metric: &str, bucket_ms: u64) -> String {
    format!("{metric}.le_{bucket_ms}")
}
'@
New-DetCommit -Repo $anaDir -Message "Add histogram bucket metric recorder" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll
Invoke-Git -Cwd $anaDir -GitArgs @("checkout", "--detach", "main~1")

# Parent .git/config URL mismatch (detected by HealthIssueKind::UrlConfigMismatch)
$staleAnalyticsUrl = Join-Path $origins "analytics-old.git"
Invoke-Git -Cwd $demoApp -GitArgs @("config", "submodule.libs/analytics.url", $staleAnalyticsUrl)

# 4f. libs/experimental: registered in .gitmodules but uninitialized
Invoke-Git -Cwd $demoApp -GitArgs @("submodule", "deinit", "-f", "--", "libs/experimental")

# 4g. Root ignored files (.env & .env.local) present on disk for Worktree Spin-Out copy preview
Write-Utf8File -Path (Join-Path $demoApp ".env") -Content @'
SUBFLOW_ENV=development
API_BASE_URL=http://localhost:8080
LOG_LEVEL=debug
'@
Write-Utf8File -Path (Join-Path $demoApp ".env.local") -Content @'
LOCAL_FEATURE_FLAGS=graph_lanes,token_cache
AUTH_TIMEOUT_MS=5000
'@

# 4h. Root linked worktrees: 1 locked worktree with 1 dirty file + 1 prunable stale worktree record
Write-Host "Creating locked and prunable worktrees for demo-app..."
Invoke-Git -Cwd $demoApp -GitArgs @("worktree", "add", "-b", "hotfix/auth-timeout", $hotfixWorktree, "main")
Invoke-Git -Cwd $demoApp -GitArgs @("worktree", "lock", "--reason", "Release validation in progress", $hotfixWorktree)
Write-Utf8File -Path (Join-Path $hotfixWorktree "src/config.rs") -Content @'
pub struct AppConfig {
    pub auth_timeout_ms: u64,
    pub max_workers: usize,
    pub telemetry_enabled: bool,
}

pub fn default_timeout_ms() -> u64 {
    6500
}

pub fn load_app_config() -> AppConfig {
    AppConfig {
        auth_timeout_ms: default_timeout_ms(),
        max_workers: 12,
        telemetry_enabled: true,
    }
}
'@

Invoke-Git -Cwd $demoApp -GitArgs @("worktree", "add", "-b", "chore/stale-experiment", $staleWorktree, "main")
Remove-DirectoryForce -TargetPath $staleWorktree

# ============================================================================
# 5. Build sibling conflict repository: demo-app-conflict
# ============================================================================
Write-Host "Creating sibling conflict repository demo-app-conflict..."
Invoke-Git -Cwd $conflictRepo -GitArgs @("init", "-b", "main")
Initialize-RepoConfig -Repo $conflictRepo
Invoke-Git -Cwd $conflictRepo -GitArgs @("config", "merge.conflictStyle", "diff3")

Write-Utf8File -Path (Join-Path $conflictRepo "README.md") -Content @'
# SubFlow Conflict Fixture

Paused mid-merge with both a diff3 text conflict (`src/config.rs`)
and a mode-160000 submodule gitlink conflict (`libs/core`).
'@
Write-Utf8File -Path (Join-Path $conflictRepo "src/config.rs") -Content @'
pub struct RuntimeConfig {
    pub worker_threads: usize,
    pub retry_budget: u32,
    pub request_timeout_ms: u64,
    pub cache_ttl_secs: u64,
}

pub fn default_runtime_config() -> RuntimeConfig {
    RuntimeConfig {
        worker_threads: 8,
        retry_budget: 3,
        request_timeout_ms: 4000,
        cache_ttl_secs: 300,
    }
}
'@
Invoke-Git -Cwd $conflictRepo -GitArgs @("submodule", "add", "-b", "main", $coreOrigin, "libs/core")
$conflictCore = Join-Path $conflictRepo "libs/core"
Initialize-RepoConfig -Repo $conflictCore
Invoke-Git -Cwd $conflictCore -GitArgs @("checkout", "v1.1.0")
Invoke-Git -Cwd $conflictRepo -GitArgs @("add", "README.md", "src/config.rs", ".gitmodules", "libs/core")
New-DetCommit -Repo $conflictRepo -Message "Base workspace configuration for conflict fixture"

# Create two genuinely divergent (unmerged) commits inside demo-app-conflict/libs/core from v1.1.0
Invoke-Git -Cwd $conflictCore -GitArgs @("checkout", "-b", "core-conflict-a", "v1.1.0")
Write-Utf8File -Path (Join-Path $conflictCore "src/concurrency.rs") -Content @'
pub const ENGINE_CONCURRENCY: usize = 8;

pub fn recommended_concurrency() -> usize {
    ENGINE_CONCURRENCY
}
'@
New-DetCommit -Repo $conflictCore -Message "Tune engine concurrency ceiling to 8" -StageAll
$coreShaA = ((Get-GitOutput -Cwd $conflictCore -GitArgs @("rev-parse", "HEAD")) -join "").Trim()

Invoke-Git -Cwd $conflictCore -GitArgs @("checkout", "-b", "core-conflict-b", "v1.1.0")
Write-Utf8File -Path (Join-Path $conflictCore "src/concurrency.rs") -Content @'
pub const ENGINE_CONCURRENCY: usize = 16;

pub fn recommended_concurrency() -> usize {
    ENGINE_CONCURRENCY
}
'@
New-DetCommit -Repo $conflictCore -Message "Expand engine concurrency ceiling to 16" -Author "Sam Chen" -Email "sam@subflow.dev" -StageAll
$coreShaB = ((Get-GitOutput -Cwd $conflictCore -GitArgs @("rev-parse", "HEAD")) -join "").Trim()

# Branch A: modify src/config.rs and point libs/core to core-conflict-a
Invoke-Git -Cwd $conflictRepo -GitArgs @("checkout", "-b", "branch-a", "main")
Write-Utf8File -Path (Join-Path $conflictRepo "src/config.rs") -Content @'
pub struct RuntimeConfig {
    pub worker_threads: usize,
    pub retry_budget: u32,
    pub request_timeout_ms: u64,
    pub cache_ttl_secs: u64,
}

pub fn default_runtime_config() -> RuntimeConfig {
    RuntimeConfig {
        worker_threads: 6,
        retry_budget: 2,
        request_timeout_ms: 2500,
        cache_ttl_secs: 180,
    }
}
'@
Invoke-Git -Cwd $conflictCore -GitArgs @("checkout", $coreShaA)
Invoke-Git -Cwd $conflictRepo -GitArgs @("add", "src/config.rs", "libs/core")
New-DetCommit -Repo $conflictRepo -Message "branch-a: tighten latency budget and pin core-conflict-a"

# Branch B: modify overlapping lines in src/config.rs and point libs/core to core-conflict-b
Invoke-Git -Cwd $conflictRepo -GitArgs @("checkout", "-b", "branch-b", "main")
Write-Utf8File -Path (Join-Path $conflictRepo "src/config.rs") -Content @'
pub struct RuntimeConfig {
    pub worker_threads: usize,
    pub retry_budget: u32,
    pub request_timeout_ms: u64,
    pub cache_ttl_secs: u64,
}

pub fn default_runtime_config() -> RuntimeConfig {
    RuntimeConfig {
        worker_threads: 16,
        retry_budget: 5,
        request_timeout_ms: 7500,
        cache_ttl_secs: 600,
    }
}
'@
Invoke-Git -Cwd $conflictCore -GitArgs @("checkout", $coreShaB)
Invoke-Git -Cwd $conflictRepo -GitArgs @("add", "src/config.rs", "libs/core")
New-DetCommit -Repo $conflictRepo -Message "branch-b: scale throughput pool and pin core-conflict-b" -Author "Sam Chen" -Email "sam@subflow.dev"

# Switch back to branch-a and trigger merge conflict with branch-b (expected exit code 1)
Invoke-Git -Cwd $conflictRepo -GitArgs @("checkout", "branch-a")
Invoke-Git -Cwd $conflictCore -GitArgs @("checkout", $coreShaA)

$mergeTs = Get-NextDetTimestamp
$mergeEnv = @{
    "GIT_AUTHOR_NAME"     = "Alex Rivera"
    "GIT_AUTHOR_EMAIL"    = "alex@subflow.dev"
    "GIT_AUTHOR_DATE"     = $mergeTs
    "GIT_COMMITTER_NAME"  = "Alex Rivera"
    "GIT_COMMITTER_EMAIL" = "alex@subflow.dev"
    "GIT_COMMITTER_DATE"  = $mergeTs
}
$mergeExit = Invoke-Git -Cwd $conflictRepo -GitArgs @("merge", "branch-b") -Env $mergeEnv -ExpectedExitCodes @(1) -ReturnExitCode
if ($mergeExit -ne 1) {
    throw "Expected 'git merge branch-b' to exit with code 1 (merge conflict), got $mergeExit"
}

# Verify expected conflicts exist in demo-app-conflict
$conflictLines = Get-GitOutput -Cwd $conflictRepo -GitArgs @("status", "--porcelain")
$conflictStatus = $conflictLines -join "`n"
if ($conflictStatus -notmatch '(?m)^UU src/config\.rs$') {
    throw "Missing expected text conflict 'UU src/config.rs' in demo-app-conflict:`n$conflictStatus"
}
if ($conflictStatus -notmatch '(?m)^UU libs/core$') {
    throw "Missing expected submodule conflict 'UU libs/core' in demo-app-conflict:`n$conflictStatus"
}

$conflictText = Get-Content -Path (Join-Path $conflictRepo "src/config.rs") -Raw
if ($conflictText -notmatch '\|\|\|\|\|\|\|') {
    throw "Expected diff3 base conflict markers ('|||||||') in demo-app-conflict/src/config.rs"
}

# ============================================================================
# 6. Summary
# ============================================================================
$rootHead = ((Get-GitOutput -Cwd $demoApp -GitArgs @("rev-parse", "HEAD")) -join "").Trim()
$submoduleLines = Get-GitOutput -Cwd $demoApp -GitArgs @("submodule", "status", "--recursive")
$worktreeLines = (Get-GitOutput -Cwd $demoApp -GitArgs @("worktree", "list", "--porcelain")) | Where-Object { $_ -like "worktree *" }

Write-Host ""
Write-Host "Deterministic docs fixture ready at:" -ForegroundColor Green
Write-Host "  Root repo     : $demoApp" -ForegroundColor Cyan
Write-Host "  Conflict repo : $conflictRepo" -ForegroundColor Cyan
Write-Host "  Root HEAD SHA : $rootHead"
Write-Host "  Submodules    : $($submoduleLines.Count)"
Write-Host "  Worktrees     : $($worktreeLines.Count) (1 main + 1 locked + 1 prunable)"
Write-Host "  Conflicts     : $($conflictLines -join ', ')"
exit 0
