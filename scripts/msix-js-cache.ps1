# Writes the V8 code caches of the sdkjs bundles into an MSIX layout that
# stage-msix.ps1 staged with -SkipJsCache. It has to run on the architecture
# of the layout: x2t.exe makes the caches, and a cache is only valid for the
# V8 of its own architecture.
param(
    [Parameter(Mandatory)][string]$Layout
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "msix-common.ps1")

New-JsCaches (Resolve-Path -LiteralPath $Layout).Path
