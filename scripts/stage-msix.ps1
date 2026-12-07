# DRAFT, never run. Builds the loose folder an MSIX is packed from: the app
# executable plus the resources of tauri.windows.conf.json, laid out as the NSIS
# installer lays them out in its install folder.
param(
    [Parameter(Mandatory)][string]$Target,
    [Parameter(Mandatory)][string]$OutDir
)
$ErrorActionPreference = "Stop"

$tauri = (Resolve-Path (Join-Path $PSScriptRoot "..\src-tauri")).Path
$conf = Get-Content (Join-Path $tauri "tauri.conf.json") -Raw | ConvertFrom-Json
$winConf = Get-Content (Join-Path $tauri "tauri.windows.conf.json") -Raw | ConvertFrom-Json
$exeName = "$($conf.mainBinaryName).exe"
$exe = Join-Path $tauri "target\$Target\release\$exeName"
if (-not (Test-Path $exe -PathType Leaf)) { throw "main executable not found: $exe" }

if (Test-Path $OutDir) { Remove-Item $OutDir -Recurse -Force }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
Copy-Item $exe (Join-Path $OutDir $exeName)

# Key: source relative to src-tauri, a file or a "folder/*" pattern.
# Value: destination relative to the app folder.
foreach ($entry in $winConf.bundle.resources.PSObject.Properties) {
    $source = Join-Path $tauri $entry.Name
    $dest = Join-Path $OutDir $entry.Value
    if ($entry.Name.Contains('*')) {
        $items = @(Get-ChildItem -Path $source)
        if ($items.Count -eq 0) { throw "resource pattern matches nothing: $($entry.Name)" }
        New-Item -ItemType Directory -Path $dest -Force | Out-Null
        foreach ($item in $items) {
            Copy-Item $item.FullName -Destination $dest -Recurse -Force
        }
    } else {
        if (-not (Test-Path $source -PathType Leaf)) { throw "resource missing: $($entry.Name)" }
        New-Item -ItemType Directory -Path (Split-Path $dest -Parent) -Force | Out-Null
        Copy-Item $source $dest -Force
    }
}

# Files the app writes at run time must never ship: the package folder is read-only.
$stray = @(Get-ChildItem $OutDir -Recurse -File |
    Where-Object { $_.Name -in "sdk-all.cache", "DoctRenderer.config", "font_selection.bin" })
if ($stray.Count -gt 0) { throw "run-time files in the layout: $($stray.FullName -join ', ')" }

$files = @(Get-ChildItem $OutDir -Recurse -File)
$sizeMb = [math]::Round(($files | Measure-Object Length -Sum).Sum / 1MB, 1)
Write-Host "MSIX layout for $($Target): $($files.Count) files, $sizeMb MB in $OutDir"
