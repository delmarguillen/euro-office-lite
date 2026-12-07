# Functions shared by the MSIX scripts and the workflow that calls them.
# Dot-source it: . (Join-Path $PSScriptRoot "msix-common.ps1")

# The Store version of an app version, without its fourth part:
# 1.<stage>.<minor*100+patch>, where stage is 0 for alpha and 1 for beta.
# 0.18.5-alpha gives 1.0.1805. Versions must only ever grow in the Store, so
# anything this mapping was not decided for is refused.
function Get-StoreVersionPrefix([string]$AppVersion) {
    if ($AppVersion -notmatch '^0\.(\d+)\.(\d+)-(alpha|beta)$') {
        throw "app version '$AppVersion' has no Store version: only 0.<minor>.<patch>-alpha and -beta are mapped"
    }
    $minor = [int]$Matches[1]
    $patch = [int]$Matches[2]
    $stages = @{ alpha = 0; beta = 1 }
    $stage = $stages[$Matches[3]]
    if ($patch -gt 99) {
        throw "app version '$AppVersion' has no Store version: the patch must be 99 or less"
    }
    $build = $minor * 100 + $patch
    if ($build -gt 65535) {
        throw "app version '$AppVersion' has no Store version: $build does not fit in a version part"
    }
    return "1.$stage.$build"
}

# The Partner Center values the manifest still lacks, as "placeholder (where
# to find it)". Empty when the manifest is ready.
function Get-PendingIdentity([string]$ManifestPath) {
    $package = ([xml](Get-Content -LiteralPath $ManifestPath -Raw)).Package
    $values = [ordered]@{
        'Package/Identity/Name'                   = $package.Identity.Name
        'Package/Identity/Publisher'              = $package.Identity.Publisher
        'Package/Properties/PublisherDisplayName' = $package.Properties.PublisherDisplayName
    }
    $pending = @()
    foreach ($field in $values.Keys) {
        $value = [string]$values[$field]
        if ($value -match '^__[A-Z_]+__$' -or $value.Trim() -eq '') {
            $pending += "$value (Partner Center > Product identity > $field)"
        }
    }
    return $pending
}
