# Packs the x64 and ARM64 layouts of stage-msix.ps1 and checks what came out.
# Each architecture is its own .msix, packed with the winapp CLI from a
# manifest with its own minimum Windows.
# -Kind Store: the two joined with makeappx into one unsigned .msixbundle, for
# the Microsoft Store, which signs it itself. It needs the Partner Center
# identity in the manifest. makeappx refuses a bundle whose packages declare
# different Dependencies, so this fails until the Store format is decided.
# -Kind SideloadTest: the two .msix, not bundled, with the fixed identity of a
# test package and signed with a certificate made for this run, for
# Add-AppxPackage on a test machine.
param(
    [Parameter(Mandatory)][string]$X64Dir,
    [Parameter(Mandatory)][string]$Arm64Dir,
    [Parameter(Mandatory)][string]$OutDir,
    [Parameter(Mandatory)][ValidateSet("Store", "SideloadTest")][string]$Kind,
    # Fourth part of the test packages' version: a higher one installs over a
    # lower one. The Store bundle always has 0 there, as the Store requires.
    [ValidateRange(1, 65535)][int]$TestRevision = 1
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "msix-common.ps1")

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..")).Path
$tauri = Join-Path $root "src-tauri"
$sourceManifest = Join-Path $tauri "msix/Package.appxmanifest"

$pending = @(Get-PendingIdentity $sourceManifest)
if ($Kind -eq "Store" -and $pending.Count -gt 0) {
    throw "Package.appxmanifest lacks the Partner Center identity: $($pending -join '; ')"
}
if (-not (Get-Command winapp -ErrorAction SilentlyContinue)) {
    throw "the winapp CLI is not on PATH (https://github.com/microsoft/WinAppCli)"
}

$conf = Get-Content -LiteralPath (Join-Path $tauri "tauri.conf.json") -Raw | ConvertFrom-Json
$versionPrefix = Get-StoreVersionPrefix $conf.version
$exeName = "$($conf.mainBinaryName).exe"
$manifestText = Get-Content -LiteralPath $sourceManifest -Raw
if ($Kind -eq "SideloadTest") { $manifestText = ConvertTo-SideloadTestManifest $manifestText }
$publisher = (Read-XmlText $manifestText).Package.Identity.Publisher
$layouts = [ordered]@{ x64 = $X64Dir; arm64 = $Arm64Dir }

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
# RUNNER_TEMP only exists on a GitHub runner.
$tempRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$work = Join-Path $tempRoot "msix-work-$($Kind.ToLowerInvariant())"
if (Test-Path -LiteralPath $work) { Remove-Item -LiteralPath $work -Recurse -Force }
New-Item -ItemType Directory -Path $work -Force | Out-Null

Add-Type -AssemblyName System.IO.Compression.FileSystem

function Invoke-Winapp([string[]]$Arguments) {
    winapp @Arguments
    if ($LASTEXITCODE -ne 0) { throw "winapp $($Arguments[0..1] -join ' ') exited $LASTEXITCODE" }
}

# The manifest of one architecture at `Version`, in a folder of its own.
function Write-PackageManifest([string]$Folder, [string]$Version, [string]$Architecture) {
    New-Item -ItemType Directory -Path $Folder -Force | Out-Null
    $path = Join-Path $Folder "Package.appxmanifest"
    $stamped = New-PackageManifest $manifestText $Version $Architecture
    Set-Content -LiteralPath $path -Value $stamped -Encoding utf8 -NoNewline
    return $path
}

# Every logo the manifest names, in all scales and target sizes, made from
# the app icon and put in both layouts. A layout packed before starts clean.
function Add-Logos([string]$Manifest) {
    Invoke-Winapp @("manifest", "update-assets", (Join-Path $tauri "icons/icon.png"), "--manifest", $Manifest)
    $assets = Join-Path (Split-Path $Manifest -Parent) "Assets"
    foreach ($layout in $layouts.Values) {
        $target = Join-Path $layout "Assets"
        if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Recurse -Force }
        Copy-Item -LiteralPath $assets -Destination $target -Recurse
    }
}

function Read-ZipText($Archive, [string]$EntryName) {
    $entry = $Archive.GetEntry($EntryName)
    if (-not $entry) { throw "$EntryName is missing" }
    $reader = [IO.StreamReader]::new($entry.Open())
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}

# One .msix: the files every package must hold, its version, its
# architecture and its minimum Windows.
function Test-Package([string]$Path, [string]$Version, [string]$Architecture) {
    $name = Split-Path $Path -Leaf
    $package = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        $names = @($package.Entries | ForEach-Object FullName)
        foreach ($needed in "AppxManifest.xml", "resources.pri", $exeName, "binaries/x2t.exe", "binaries/DoctRenderer.config") {
            if ($names -notcontains $needed) { throw "$($name): $needed is missing" }
        }
        foreach ($logo in "StoreLogo", "Square150x150Logo", "Square44x44Logo") {
            if (-not ($names -like "Assets/$logo*")) { throw "$($name): no Assets/$logo*" }
        }
        $xmlText = Read-ZipText $package "AppxManifest.xml"
    } finally { $package.Dispose() }
    Write-Host "::group::AppxManifest.xml of $name ($($names.Count) entries)"
    Write-Host $xmlText
    Write-Host "::endgroup::"
    $manifest = (Read-XmlText $xmlText).Package
    if ($manifest.Identity.Version -ne $Version) { throw "$($name): version $($manifest.Identity.Version), expected $Version" }
    if ($manifest.Identity.ProcessorArchitecture -ne $Architecture) {
        throw "$($name): architecture $($manifest.Identity.ProcessorArchitecture), expected $Architecture"
    }
    $minVersion = $manifest.Dependencies.TargetDeviceFamily.MinVersion
    if ($minVersion -ne $MsixMinVersion[$Architecture]) {
        throw "$($name): MinVersion $minVersion, expected $($MsixMinVersion[$Architecture])"
    }
}

# A bundle must hold exactly the x64 and the ARM64 package at `Version`, each
# with its own minimum Windows, signed or not as expected.
function Test-Bundle([string]$Path, [string]$Version, [bool]$ExpectSigned) {
    $name = Split-Path $Path -Leaf
    $extracted = Join-Path $work ("verify-" + [IO.Path]::GetFileNameWithoutExtension($Path))
    New-Item -ItemType Directory -Path $extracted -Force | Out-Null
    $bundle = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        $signed = @($bundle.Entries | ForEach-Object FullName) -contains "AppxSignature.p7x"
        if ($signed -ne $ExpectSigned) { throw "$($name): signed=$signed, expected $ExpectSigned" }
        $bundleManifest = Read-ZipText $bundle "AppxMetadata/AppxBundleManifest.xml"
        $inner = @($bundle.Entries | Where-Object { $_.FullName -like "*.msix" })
        foreach ($entry in $inner) {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $extracted $entry.Name), $true)
        }
    } finally { $bundle.Dispose() }
    Write-Host "::group::AppxBundleManifest.xml of $name"
    Write-Host $bundleManifest
    Write-Host "::endgroup::"
    $problems = @(Get-BundleManifestProblems $bundleManifest $Version)
    if ($problems.Count -gt 0) { throw "$($name): $($problems -join '; ')" }
    if ($inner.Count -ne 2) { throw "$($name): expected 2 packages, found $($inner.Count)" }
    foreach ($architecture in $layouts.Keys) {
        $package = @(Get-ChildItem -LiteralPath $extracted -Filter "*_$architecture.msix")
        if ($package.Count -ne 1) { throw "$($name): no single $architecture package" }
        Test-Package $package[0].FullName $Version $architecture
    }
}

# One unsigned .msix per architecture in `Folder`, each from its own
# manifest, named EOLite_<version>_<architecture><Suffix>.msix.
function New-Packages([string]$Version, [string]$Folder, [string]$Suffix) {
    New-Item -ItemType Directory -Path $Folder -Force | Out-Null
    foreach ($architecture in $layouts.Keys) {
        $manifest = Write-PackageManifest (Join-Path $work $architecture) $Version $architecture
        $msix = Join-Path $Folder "EOLite_${Version}_$architecture$Suffix.msix"
        Invoke-Winapp @("pack", $layouts[$architecture], "--manifest", $manifest, "--output", $msix, "--no-sign")
        Test-Package $msix $Version $architecture
    }
}

# The packages joined with makeappx. The bundle takes `Version`, as its
# packages do.
function New-Bundle([string]$Version, [string]$Path) {
    $packages = Join-Path $work "packages"
    New-Packages $Version $packages ""
    Invoke-Winapp @("tool", "makeappx", "bundle", "/o", "/bv", $Version, "/d", $packages, "/p", $Path)
}

function Test-Signed([string]$Path) {
    $archive = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        $signed = @($archive.Entries | ForEach-Object FullName) -contains "AppxSignature.p7x"
    } finally { $archive.Dispose() }
    if (-not $signed) { throw "$(Split-Path $Path -Leaf) is not signed" }
}

# The certificate subject must equal the manifest Publisher. The key never
# leaves this run: only the public .cer is kept.
function Set-TestSignature([string[]]$Paths) {
    $certificate = New-SelfSignedCertificate -Type Custom -KeyUsage DigitalSignature -CertStoreLocation "Cert:\CurrentUser\My" -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}") -Subject $publisher -FriendlyName $SideloadTestIdentity.DisplayName -NotAfter (Get-Date).AddDays(30)
    $pfx = Join-Path $work "sideload-test.pfx"
    $password = [guid]::NewGuid().ToString("N")
    try {
        Export-PfxCertificate -Cert $certificate -FilePath $pfx -Password (ConvertTo-SecureString $password -AsPlainText -Force) | Out-Null
        Export-Certificate -Cert $certificate -FilePath (Join-Path $OutDir "EOLite-sideload-test.cer") | Out-Null
        Invoke-Winapp (@("tool", "signtool", "sign", "/fd", "SHA256", "/f", $pfx, "/p", $password) + $Paths)
    } finally {
        Remove-Item -LiteralPath $pfx -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath ("Cert:\CurrentUser\My\" + $certificate.Thumbprint) -Force -ErrorAction SilentlyContinue
    }
}

# The Store bundle: unsigned, revision 0.
function New-StoreBundle {
    $version = "$versionPrefix.0"
    Add-Logos (Write-PackageManifest (Join-Path $work "logos") $version "x64")
    $bundle = Join-Path $OutDir "EOLite_${version}_x64_arm64_store-unsigned.msixbundle"
    New-Bundle $version $bundle
    Test-Bundle $bundle $version $false
}

# The test packages, signed, straight in the output folder.
function New-SideloadTestPackages {
    $version = "$versionPrefix.$TestRevision"
    Add-Logos (Write-PackageManifest (Join-Path $work "logos") $version "x64")
    New-Packages $version $OutDir "_sideload-test"
    $packages = @(Get-ChildItem -LiteralPath $OutDir -Filter "*_sideload-test.msix" | ForEach-Object FullName)
    Set-TestSignature $packages
    foreach ($package in $packages) { Test-Signed $package }
}

if ($Kind -eq "Store") { New-StoreBundle } else { New-SideloadTestPackages }

Get-ChildItem -LiteralPath $OutDir -File | Select-Object Name, @{N='Size(MB)';E={[math]::Round($_.Length/1MB,2)}}
