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

# The oldest Windows each package installs on. ARM64 needs Windows 11:
# Windows 10 on ARM does not run x64 code, and x2t.exe is x64 in both.
$MsixMinVersion = [ordered]@{
    x64   = '10.0.19041.0'
    arm64 = '10.0.22000.0'
}

# The identity of the sideload test package: fixed values no Store package
# has, so the two are never mistaken for each other.
$SideloadTestIdentity = [ordered]@{
    Name                 = 'EOLite.SideloadTest'
    Publisher            = 'CN=EOLite Sideload Test'
    PublisherDisplayName = 'EOLite sideload test (not for distribution)'
    DisplayName          = 'EOLite (sideload test)'
}

# An XML document that keeps the layout of the text, for a readable log.
function Read-XmlText([string]$Text) {
    $xml = New-Object System.Xml.XmlDocument
    $xml.PreserveWhitespace = $true
    $xml.LoadXml($Text)
    return , $xml
}

# The manifest with the identity and names of the sideload test package.
function ConvertTo-SideloadTestManifest([string]$ManifestText) {
    $xml = Read-XmlText $ManifestText
    $package = $xml.Package
    $package.Identity.SetAttribute('Name', $SideloadTestIdentity.Name)
    $package.Identity.SetAttribute('Publisher', $SideloadTestIdentity.Publisher)
    $package.Properties['PublisherDisplayName'].InnerText = $SideloadTestIdentity.PublisherDisplayName
    $package.Properties['DisplayName'].InnerText = $SideloadTestIdentity.DisplayName
    foreach ($application in @($package.Applications.Application)) {
        $application.VisualElements.SetAttribute('DisplayName', $SideloadTestIdentity.DisplayName)
    }
    return $xml.OuterXml
}

# The manifest of one package of the bundle: its version, its architecture and
# the oldest Windows it installs on. The source has 0.0.0.0 in both places, so
# a manifest that was not stamped never installs.
function New-PackageManifest([string]$ManifestText, [string]$Version, [string]$Architecture) {
    $minVersion = $MsixMinVersion[$Architecture]
    if (-not $minVersion) { throw "no minimum Windows version for architecture '$Architecture'" }
    $xml = Read-XmlText $ManifestText
    $identity = $xml.Package.Identity
    $family = $xml.Package.Dependencies.TargetDeviceFamily
    if ($identity.Version -ne '0.0.0.0') { throw "Package.appxmanifest has Version $($identity.Version), not 0.0.0.0 to stamp" }
    if ($family.MinVersion -ne '0.0.0.0') { throw "Package.appxmanifest has MinVersion $($family.MinVersion), not 0.0.0.0 to stamp" }
    $identity.SetAttribute('Version', $Version)
    $identity.SetAttribute('ProcessorArchitecture', $Architecture)
    $family.SetAttribute('MinVersion', $minVersion)
    return $xml.OuterXml
}

# What is wrong with the AppxBundleManifest.xml of a bundle: it must hold the
# x64 and the ARM64 package at `Version`, each with its own minimum Windows.
# Empty when nothing is.
function Get-BundleManifestProblems([string]$BundleManifestText, [string]$Version) {
    $bundle = (Read-XmlText $BundleManifestText).Bundle
    $problems = @()
    if ($bundle.Identity.Version -ne $Version) {
        $problems += "bundle version $($bundle.Identity.Version), expected $Version"
    }
    $packages = @($bundle.Packages.Package | Where-Object { $_.Type -eq 'application' })
    $architectures = ($packages | ForEach-Object { $_.Architecture } | Sort-Object) -join ','
    if ($architectures -ne 'arm64,x64') {
        $problems += "application packages for '$architectures', expected arm64,x64"
    }
    foreach ($package in $packages) {
        $architecture = $package.Architecture
        if ($package.Version -ne $Version) {
            $problems += "$architecture package version $($package.Version), expected $Version"
        }
        $found = @($package.Dependencies.TargetDeviceFamily | ForEach-Object { $_.MinVersion }) -join ','
        $expected = $MsixMinVersion[$architecture]
        if ($found -ne $expected) {
            $problems += "$architecture package MinVersion '$found', expected $expected"
        }
    }
    return $problems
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
