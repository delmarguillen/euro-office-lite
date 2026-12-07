# Functions shared by the MSIX scripts and the workflow that calls them.
# Dot-source it: . (Join-Path $PSScriptRoot "msix-common.ps1")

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
