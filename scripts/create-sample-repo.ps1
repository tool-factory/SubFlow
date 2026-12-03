param(
    [string]$BaseDir = (Join-Path (Split-Path $PSScriptRoot -Parent) "sample-sandbox")
)

$ErrorActionPreference = "Stop"

# Ensure user PATH (including MinGit) is available
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($userPath) {
    $env:PATH = "$userPath;$env:PATH"
}

function Invoke-Git {
    param(
        [string]$Cwd,
        [string[]]$GitArgs
    )
    Push-Location $Cwd
    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $output = & git -c protocol.file.allow=always @GitArgs 2>&1
        if ($LASTEXITCODE -ne 0) {
            throw "git $($GitArgs -join ' ') failed in $Cwd (exit $LASTEXITCODE):`n$($output -join "`n")"
        }
    } finally {
        $ErrorActionPreference = $prevPref
        Pop-Location
    }
}

function New-OriginRepo {
    param(
        [string]$OriginsRoot,
        [string]$Name,
        [string]$FileName,
        [string]$Content
    )
    $barePath = Join-Path $OriginsRoot "$Name.git"
    $seedPath = Join-Path $OriginsRoot "_seed-$Name"

    New-Item -ItemType Directory -Path $barePath -Force | Out-Null
    Invoke-Git $barePath @("init", "--bare", "-b", "main")

    New-Item -ItemType Directory -Path $seedPath -Force | Out-Null
    Invoke-Git $seedPath @("init", "-b", "main")
    Invoke-Git $seedPath @("config", "user.name", "Demo Developer")
    Invoke-Git $seedPath @("config", "user.email", "dev@subflow.local")
    Set-Content -Path (Join-Path $seedPath $FileName) -Value $Content -Encoding UTF8
    Invoke-Git $seedPath @("add", ".")
    Invoke-Git $seedPath @("commit", "-m", "Initial commit for $Name")
    Invoke-Git $seedPath @("remote", "add", "origin", $barePath)
    Invoke-Git $seedPath @("push", "-u", "origin", "main")

    Remove-Item -Recurse -Force $seedPath
    return $barePath
}

if (Test-Path $BaseDir) {
    Write-Host "Resetting existing sample sandbox at $BaseDir ..."
    Remove-Item -Recurse -Force $BaseDir
}

$origins = Join-Path $BaseDir "origins"
$demoApp = Join-Path $BaseDir "demo-app"
New-Item -ItemType Directory -Path $origins -Force | Out-Null
New-Item -ItemType Directory -Path $demoApp -Force | Out-Null

Write-Host "Creating local bare origin repositories..."
$mathOrigin = New-OriginRepo $origins "math-kit" "math.rs" "pub fn add(a: i32, b: i32) -> i32 { a + b }`n"
$coreOrigin = New-OriginRepo $origins "core" "core.rs" "pub fn version() -> &'static str { `"0.1.0`" }`n"
$uiOrigin = New-OriginRepo $origins "ui-kit" "button.rs" "pub struct Button { pub label: String }`n"
$authOrigin = New-OriginRepo $origins "auth" "token.rs" "pub fn verify(_token: &str) -> bool { true }`n"
$analyticsOrigin = New-OriginRepo $origins "analytics" "events.rs" "pub fn track(_event: &str) {}`n"
$expOrigin = New-OriginRepo $origins "experimental" "lab.rs" "pub const ENABLED: bool = false;`n"

# Add nested submodule `vendor/math-kit` into `core` origin
Write-Host "Adding nested submodule vendor/math-kit into core..."
$coreWork = Join-Path $origins "_work-core"
Invoke-Git $origins @("clone", $coreOrigin, $coreWork)
Invoke-Git $coreWork @("config", "user.name", "Demo Developer")
Invoke-Git $coreWork @("config", "user.email", "dev@subflow.local")
Invoke-Git $coreWork @("submodule", "add", "-b", "main", $mathOrigin, "vendor/math-kit")
Invoke-Git $coreWork @("commit", "-m", "Add nested math-kit submodule")
Invoke-Git $coreWork @("push", "origin", "main")
Remove-Item -Recurse -Force $coreWork

# Push an extra upstream commit to `analytics` so `Fetch All` / `Pull` shows behind count
$anaWork = Join-Path $origins "_work-analytics"
Invoke-Git $origins @("clone", $analyticsOrigin, $anaWork)
Invoke-Git $anaWork @("config", "user.name", "Demo Developer")
Invoke-Git $anaWork @("config", "user.email", "dev@subflow.local")
Add-Content -Path (Join-Path $anaWork "events.rs") -Value "pub fn flush() {}`n"
Invoke-Git $anaWork @("add", ".")
Invoke-Git $anaWork @("commit", "-m", "Add flush() helper")
Invoke-Git $anaWork @("push", "origin", "main")
Remove-Item -Recurse -Force $anaWork

# Create main demo-app repository
Write-Host "Creating root repository demo-app..."
Invoke-Git $demoApp @("init", "-b", "main")
Invoke-Git $demoApp @("config", "user.name", "Demo Developer")
Invoke-Git $demoApp @("config", "user.email", "dev@subflow.local")
Invoke-Git $demoApp @("config", "protocol.file.allow", "always")

Set-Content -Path (Join-Path $demoApp "README.md") -Value @"
# SubFlow Demo App

Sample multi-submodule repository created for testing SubFlow.

Submodule states:
- libs/core (Clean + nested submodule libs/core/vendor/math-kit)
- libs/ui-kit (Dirty: 1 modified + 1 untracked file)
- libs/auth (Pointer Drift: 1 new commit ahead of parent pointer)
- libs/analytics (Detached HEAD + feature branch available)
- libs/experimental (Uninitialized — test Update --init --recursive)
"@ -Encoding UTF8

Invoke-Git $demoApp @("add", ".")
Invoke-Git $demoApp @("commit", "-m", "Initial commit for demo-app")

# Add all 5 direct submodules
Write-Host "Adding submodules to demo-app..."
Invoke-Git $demoApp @("submodule", "add", "-b", "main", $coreOrigin, "libs/core")
Invoke-Git $demoApp @("submodule", "add", "-b", "main", $uiOrigin, "libs/ui-kit")
Invoke-Git $demoApp @("submodule", "add", "-b", "main", $authOrigin, "libs/auth")
Invoke-Git $demoApp @("submodule", "add", "-b", "main", $analyticsOrigin, "libs/analytics")
Invoke-Git $demoApp @("submodule", "add", "-b", "main", $expOrigin, "libs/experimental")
Invoke-Git $demoApp @("submodule", "update", "--init", "--recursive")
Invoke-Git $demoApp @("commit", "-m", "Add initial submodules")

# Configure local git identity & file protocol on all initialized submodules so commits/updates work cleanly
foreach ($rel in @("libs/core", "libs/core/vendor/math-kit", "libs/ui-kit", "libs/auth", "libs/analytics", "libs/experimental")) {
    $smDir = Join-Path $demoApp $rel
    Invoke-Git $smDir @("config", "user.name", "Demo Developer")
    Invoke-Git $smDir @("config", "user.email", "dev@subflow.local")
    Invoke-Git $smDir @("config", "protocol.file.allow", "always")
}

# 1. Make libs/ui-kit DIRTY (1 modified + 1 untracked file)
Write-Host "Setting up Dirty state in libs/ui-kit..."
$uiDir = Join-Path $demoApp "libs/ui-kit"
Add-Content -Path (Join-Path $uiDir "button.rs") -Value "`npub fn primary_button(label: &str) -> Button {`n    Button { label: label.to_string() }`n}`n"
Set-Content -Path (Join-Path $uiDir "badge.rs") -Value "pub struct Badge { pub text: String }`n" -Encoding UTF8

# 2. Make libs/auth DRIFTED (new commit inside submodule ahead of parent's recorded gitlink)
Write-Host "Setting up Pointer Drift state in libs/auth..."
$authDir = Join-Path $demoApp "libs/auth"
Add-Content -Path (Join-Path $authDir "token.rs") -Value "`npub fn refresh(token: &str) -> String { format!(`"{token}-refreshed`") }`n"
Invoke-Git $authDir @("add", ".")
Invoke-Git $authDir @("commit", "-m", "Add token refresh helper")

# 3. Make libs/analytics DETACHED HEAD (with an extra local branch for branch-switching tests)
Write-Host "Setting up Detached HEAD state in libs/analytics..."
$anaDir = Join-Path $demoApp "libs/analytics"
Invoke-Git $anaDir @("branch", "feature/metrics-v2")
Invoke-Git $anaDir @("checkout", "--detach", "HEAD~1")

# 4. Make libs/experimental UNINITIALIZED
Write-Host "Setting up Uninitialized state in libs/experimental..."
Invoke-Git $demoApp @("submodule", "deinit", "-f", "--", "libs/experimental")

Write-Host ""
Write-Host "Sample repository ready at:" -ForegroundColor Green
Write-Host "  $demoApp" -ForegroundColor Cyan
Write-Host ""
Write-Host "Launch SubFlow directly on it with:"
Write-Host "  cargo run -- `"$demoApp`""
