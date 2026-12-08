# Builds the loose folder an MSIX is packed from: the app executable plus the
# resources of tauri.windows.conf.json, laid out as the NSIS installer lays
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

# x2t compiles each sdkjs bundle and writes its cache next to it. The app
# cannot write them later, and without them every PDF export compiles again.
function New-JsCaches([string]$Layout) {
    $binaries = Join-Path $Layout "binaries"
    Push-Location $binaries
    try {
        & (Join-Path $binaries "x2t.exe") -create-js-cache
        if ($LASTEXITCODE -ne 0) { throw "x2t -create-js-cache exited $LASTEXITCODE" }
    } finally { Pop-Location }
    $caches = @(Get-ChildItem -LiteralPath (Join-Path $Layout "editors/sdkjs") -Recurse -File -Filter *.cache)
    foreach ($editor in "word", "cell", "slide") {
        if (-not ($caches | Where-Object { $_.Directory.Name -eq $editor })) {
            throw "x2t -create-js-cache wrote no cache for $editor"
        }
    }
    $empty = @($caches | Where-Object { $_.Length -eq 0 })
    if ($empty.Count -gt 0) { throw "empty V8 caches: $($empty.FullName -join ', ')" }
    Write-Host "V8 caches: $(($caches | ForEach-Object { "$($_.Directory.Name)/$($_.Name) $($_.Length)" }) -join ', ')"
}

$tauri = (Resolve-Path -LiteralPath $TauriDir).Path
$conf = Get-Content -LiteralPath (Join-Path $tauri "tauri.conf.json") -Raw | ConvertFrom-Json
$winConf = Get-Content -LiteralPath (Join-Path $tauri "tauri.windows.conf.json") -Raw | ConvertFrom-Json
$exeName = "$($conf.mainBinaryName).exe"
$exe = Join-Path $tauri "target/$Target/release/$exeName"
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "main executable not found: $exe" }

if (Test-Path -LiteralPath $OutDir) { Remove-Item -LiteralPath $OutDir -Recurse -Force }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
Copy-Item -LiteralPath $exe -Destination (Join-Path $OutDir $exeName)

# Key: source relative to src-tauri, a file or a "folder/*" pattern.
# Value: destination relative to the app folder.
foreach ($entry in $winConf.bundle.resources.PSObject.Properties) {
    $source = Join-Path $tauri $entry.Name
    $destination = Join-Path $OutDir $entry.Value
    if ($entry.Name.Contains('*')) {
        Copy-ResourcePattern $entry.Name $source $destination
        continue
    }
    if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "resource missing: $($entry.Name)" }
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
