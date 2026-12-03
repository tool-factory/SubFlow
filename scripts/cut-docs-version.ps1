param(
    [Parameter(Mandatory)][string]$ArchiveVersion,
    [Parameter(Mandatory)][string]$ArchiveLabel,
    [Parameter(Mandatory)][string]$NewLatestVersion,
    [Parameter(Mandatory)][string]$NewLatestLabel,
    [int]$Tabs = 8,
    [switch]$DryRun
)

$ErrorActionPreference = "Stop"

if ($ArchiveVersion -notmatch '^[a-z0-9][a-z0-9._-]*$') {
    throw "Invalid ArchiveVersion '$ArchiveVersion' (use lowercase alphanumeric slug like 'v3')."
}
if ($NewLatestVersion -notmatch '^[a-z0-9][a-z0-9._-]*$') {
    throw "Invalid NewLatestVersion '$NewLatestVersion' (use lowercase alphanumeric slug like 'v4')."
}
if ($ArchiveVersion -eq $NewLatestVersion) {
    throw "ArchiveVersion and NewLatestVersion must differ."
}

$RepoRoot = Split-Path $PSScriptRoot -Parent
$DocsDir = Join-Path $RepoRoot "docs"
$ContentDir = Join-Path $DocsDir "src\content\docs"
$ScreenshotsRoot = Join-Path $DocsDir "public\screenshots"
$VersionsPath = Join-Path $DocsDir "versions.json"
$DocShotPath = Join-Path $DocsDir "src\components\DocShot.astro"

if (-not (Test-Path $VersionsPath)) {
    throw "Missing versions manifest: $VersionsPath"
}

$manifest = Get-Content $VersionsPath -Raw | ConvertFrom-Json
$existingIds = @($manifest.versions | ForEach-Object { $_.id })
$existingPrefixes = @($manifest.versions | Where-Object { $_.prefix } | ForEach-Object { $_.prefix })

if ($manifest.latest -ne $ArchiveVersion) {
    throw "Expected current latest version in versions.json to be '$ArchiveVersion', found '$($manifest.latest)'."
}
if ($existingIds -contains $NewLatestVersion) {
    throw "NewLatestVersion '$NewLatestVersion' already exists in versions.json."
}

$archiveContentDir = Join-Path $ContentDir $ArchiveVersion
if (Test-Path $archiveContentDir) {
    throw "Archive directory already exists: $archiveContentDir"
}

$archiveShotsDir = Join-Path $ScreenshotsRoot $ArchiveVersion
$newShotsDir = Join-Path $ScreenshotsRoot $NewLatestVersion
if (-not (Test-Path $archiveShotsDir)) {
    throw "Expected existing latest screenshots at $archiveShotsDir"
}
if (Test-Path $newShotsDir) {
    throw "Target new-latest screenshot directory already exists: $newShotsDir"
}

# Collect root-level content entries excluding already-archived version directories
$excludedDirs = New-Object System.Collections.Generic.HashSet[string]([System.StringComparer]::OrdinalIgnoreCase)
foreach ($p in $existingPrefixes) { [void]$excludedDirs.Add($p) }
[void]$excludedDirs.Add($ArchiveVersion)
[void]$excludedDirs.Add($NewLatestVersion)

$rootEntries = Get-ChildItem -Path $ContentDir -Force | Where-Object {
    -not ($_.PSIsContainer -and $excludedDirs.Contains($_.Name))
}

$allDocFiles = @()
foreach ($entry in $rootEntries) {
    if ($entry.PSIsContainer) {
        $allDocFiles += Get-ChildItem -Path $entry.FullName -Recurse -File
    } else {
        $allDocFiles += $entry
    }
}

$shotFiles = @(Get-ChildItem -Path $archiveShotsDir -File)

Write-Output "=== SubFlow Docs Version Cut Plan ==="
Write-Output "Archive current latest : $ArchiveVersion ($ArchiveLabel) -> $archiveContentDir"
Write-Output "Promote new latest     : $NewLatestVersion ($NewLatestLabel, $Tabs tabs)"
Write-Output "Excluded version dirs  : $($excludedDirs -join ', ')"
Write-Output "Doc files to snapshot  : $($allDocFiles.Count)"
Write-Output "Screenshots to seed    : $($shotFiles.Count) ($archiveShotsDir -> $newShotsDir)"

if ($DryRun) {
    Write-Output ""
    Write-Output "[DryRun] Planned doc file copies (first 15):"
    $allDocFiles | Select-Object -First 15 | ForEach-Object {
        $rel = $_.FullName.Substring($ContentDir.Length).TrimStart('\')
        Write-Output "  $rel -> $ArchiveVersion\$rel"
    }
    Write-Output "[DryRun] Would rewrite <DocShot> version props to '$ArchiveVersion' and root-relative links to '/$ArchiveVersion/...' inside $archiveContentDir."
    Write-Output "[DryRun] Would copy screenshots to $newShotsDir and update default DocShot version to '$NewLatestVersion'."
    Write-Output "[DryRun] Would update $VersionsPath and run 'npm --prefix docs run build'."
    Write-Output "[DryRun] No files modified."
    exit 0
}

# 1. Copy root docs into archived version folder (never recursing into existing archived version dirs)
New-Item -ItemType Directory -Force -Path $archiveContentDir | Out-Null
foreach ($file in $allDocFiles) {
    $rel = $file.FullName.Substring($ContentDir.Length).TrimStart('\')
    $dest = Join-Path $archiveContentDir $rel
    $destParent = Split-Path $dest -Parent
    if (-not (Test-Path $destParent)) {
        New-Item -ItemType Directory -Force -Path $destParent | Out-Null
    }
    Copy-Item -Path $file.FullName -Destination $dest -Force
}

# 2. Rewrite <DocShot> version attribute & root-relative internal doc links inside the archived snapshot
$skipPrefixList = @($existingPrefixes + @($ArchiveVersion, $NewLatestVersion, 'screenshots', 'assets', '_astro', 'pagefind', 'favicon.png')) | Select-Object -Unique
$skipAlt = ($skipPrefixList | ForEach-Object { [regex]::Escape($_) }) -join '|'
$mdLinkRegex = [regex]("\]\(/(?!($skipAlt)(/|\)|#|$))([a-zA-Z0-9][^)\s]*)")
$hrefAttrRegex = [regex]("href=`"/(?!($skipAlt)(/|`"|#|$))([a-zA-Z0-9][^`"\s]*)")
$yamlLinkRegex = [regex]("(\blink:\s*)/(?!($skipAlt)(/|\s|$))([a-zA-Z0-9][^\s]*)")

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$archivedMdx = Get-ChildItem -Path $archiveContentDir -Recurse -File | Where-Object { $_.Extension -in @('.md', '.mdx') }

foreach ($doc in $archivedMdx) {
    $text = [System.IO.File]::ReadAllText($doc.FullName)

    # Pin <DocShot ...> tags to explicit version="$ArchiveVersion"
    $text = [regex]::Replace($text, '<DocShot\b([^>]*)>', {
        param($m)
        $attrs = $m.Groups[1].Value
        if ($attrs -match '\bversion\s*=') {
            $attrs = [regex]::Replace($attrs, '\bversion\s*=\s*"[^"]*"', "version=`"$ArchiveVersion`"")
            return "<DocShot$attrs>"
        }
        return "<DocShot version=`"$ArchiveVersion`"$attrs>"
    })

    # Rewrite root-relative internal links to /$ArchiveVersion/... and deepen relative hero image paths
    $text = $mdLinkRegex.Replace($text, "](/$ArchiveVersion/`$2")
    $text = $hrefAttrRegex.Replace($text, "href=`"/$ArchiveVersion/`$2")
    $text = $yamlLinkRegex.Replace($text, "`$1/$ArchiveVersion/`$3")
    $text = [regex]::Replace($text, '(\bfile:\s*)\.\./\.\./assets/', '$1../../../assets/')

    [System.IO.File]::WriteAllText($doc.FullName, $text, $utf8NoBom)
}

# 3. Seed new latest screenshot folder from archived screenshots so archived folder stays immutable
New-Item -ItemType Directory -Force -Path $newShotsDir | Out-Null
Copy-Item -Path (Join-Path $archiveShotsDir "*") -Destination $newShotsDir -Recurse -Force

# 4. Update default version in DocShot.astro to $NewLatestVersion
if (Test-Path $DocShotPath) {
    $dsText = [System.IO.File]::ReadAllText($DocShotPath)
    $dsText = [regex]::Replace($dsText, "version\s*=\s*'[^']*'", "version = '$NewLatestVersion'", 1)
    [System.IO.File]::WriteAllText($DocShotPath, $dsText, $utf8NoBom)
}

# 5. Update docs/versions.json
$newVersions = @()
$newVersions += [pscustomobject]@{
    id     = $NewLatestVersion
    label  = $NewLatestLabel
    prefix = ""
    status = "latest"
    tabs   = $Tabs
}
foreach ($v in $manifest.versions) {
    if ($v.id -eq $ArchiveVersion) {
        $newVersions += [pscustomobject]@{
            id     = $ArchiveVersion
            label  = $ArchiveLabel
            prefix = $ArchiveVersion
            status = "archived"
            tabs   = $v.tabs
        }
    } else {
        $newVersions += $v
    }
}

$updatedManifest = [pscustomobject]@{
    latest   = $NewLatestVersion
    versions = $newVersions
}
$jsonOut = ($updatedManifest | ConvertTo-Json -Depth 5) + "`n"
[System.IO.File]::WriteAllText($VersionsPath, $jsonOut, $utf8NoBom)

# 6. Verify docs build cleanly
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($userPath) { $env:PATH = "$userPath;$env:PATH" }
$env:ASTRO_TELEMETRY_DISABLED = "1"
npm --prefix $DocsDir run build:verify
if ($LASTEXITCODE -ne 0) {
    throw "npm --prefix docs run build:verify failed after version cut!"
}

Write-Output "Version cut complete: archived $ArchiveVersion ($ArchiveLabel), promoted $NewLatestVersion ($NewLatestLabel)."
