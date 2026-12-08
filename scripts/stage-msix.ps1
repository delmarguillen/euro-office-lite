# Builds the loose folder an MSIX is packed from: the app executable plus the
# resources of tauri.windows.conf.json (with the arm64 overrides), laid out as the NSIS installer lays
# them out in its install folder, and the V8 code caches of the sdkjs bundles.
param(
    [Parameter(Mandatory)][string]$Target,
    [Parameter(Mandatory)][string]$OutDir,
    # Where tauri.conf.json, the resources and target/ are.
    [string]$TauriDir = (Join-Path (Join-Path $PSScriptRoot "..") "src-tauri"),
    # Leaves the V8 caches out, for a machine that cannot run x2t.exe.
    [switch]$SkipJsCache
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "msix-common.ps1")

# Files that only exist once the app has run. The package folder is read-only,
# so one of them in the layout is a stale copy from the build tree.
$runTimeFiles = "sdk-all.cache", "sdk-all-min.cache", "font_selection.bin"

function Copy-ResourceFile([string]$Source, [string]$Destination) {
    New-Item -ItemType Directory -Path (Split-Path $Destination -Parent) -Force | Out-Null
    Copy-Item -LiteralPath $Source -Destination $Destination -Force
}

# "folder/*" takes the files directly in the folder and no subfolder, as
# Tauri reads the same pattern for the installer.
function Copy-ResourcePattern([string]$Pattern, [string]$Source, [string]$Destination) {
    if (-not $Pattern.EndsWith('/*')) { throw "unsupported resource pattern: $Pattern" }
    $folder = Split-Path $Source -Parent
    $files = @(Get-ChildItem -LiteralPath $folder -File)
    if ($files.Count -eq 0) { throw "resource pattern matches no file: $Pattern" }
    foreach ($file in $files) {
        Copy-ResourceFile $file.FullName (Join-Path $Destination $file.Name)
    }
}

# The resources of tauri.windows.conf.json, with the overrides the arm64 build
# gives Tauri in tauri.windows-arm64.conf.json, where a null removes an entry.
function Get-ResourceMap([string]$TauriDir, [string]$Target) {
    $map = [ordered]@{}
    $base = Get-Content -LiteralPath (Join-Path $TauriDir "tauri.windows.conf.json") -Raw | ConvertFrom-Json
    foreach ($entry in $base.bundle.resources.PSObject.Properties) { $map[$entry.Name] = $entry.Value }
    if ($Target -ne "aarch64-pc-windows-msvc") { return $map }
    $arm64 = Get-Content -LiteralPath (Join-Path $TauriDir "tauri.windows-arm64.conf.json") -Raw | ConvertFrom-Json
    foreach ($entry in $arm64.bundle.resources.PSObject.Properties) {
        if ($null -eq $entry.Value) {
            $map.Remove($entry.Name)
            continue
        }
        $map[$entry.Name] = $entry.Value
    }
    return $map
}

$tauri = (Resolve-Path -LiteralPath $TauriDir).Path
$conf = Get-Content -LiteralPath (Join-Path $tauri "tauri.conf.json") -Raw | ConvertFrom-Json
$resources = Get-ResourceMap $tauri $Target
$exeName = "$($conf.mainBinaryName).exe"
$exe = Join-Path $tauri "target/$Target/release/$exeName"
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "main executable not found: $exe" }

if (Test-Path -LiteralPath $OutDir) { Remove-Item -LiteralPath $OutDir -Recurse -Force }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
Copy-Item -LiteralPath $exe -Destination (Join-Path $OutDir $exeName)

# Key: source relative to src-tauri, a file or a "folder/*" pattern.
# Value: destination relative to the app folder.
foreach ($name in $resources.Keys) {
    $source = Join-Path $tauri $name
    $destination = Join-Path $OutDir $resources[$name]
    if ($name.Contains('*')) {
        Copy-ResourcePattern $name $source $destination
        continue
    }
    if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "resource missing: $name" }
    Copy-ResourceFile $source $destination
}

$stray = @(Get-ChildItem -LiteralPath $OutDir -Recurse -File | Where-Object { $_.Name -in $runTimeFiles })
if ($stray.Count -gt 0) { throw "run-time files in the layout: $($stray.FullName -join ', ')" }

# The app refuses to export a PDF without the config next to x2t.
foreach ($needed in "binaries/x2t.exe", "binaries/DoctRenderer.config") {
    if (-not (Test-Path -LiteralPath (Join-Path $OutDir $needed) -PathType Leaf)) { throw "$needed is missing from the layout" }
}

if (-not $SkipJsCache) { New-JsCaches $OutDir }

$files = @(Get-ChildItem -LiteralPath $OutDir -Recurse -File)
$sizeMb = [math]::Round(($files | Measure-Object Length -Sum).Sum / 1MB, 1)
Write-Host "MSIX layout for $($Target): $($files.Count) files, $sizeMb MB in $OutDir"
