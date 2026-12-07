# Packs the x64 and ARM64 layouts of stage-msix.ps1 into one .msixbundle with
# the winapp CLI, unsigned for the Microsoft Store, and checks what came out.
# -TestSign adds a second bundle signed with a certificate made for this run,
# for Add-AppxPackage on a test machine.
param(
    [Parameter(Mandatory)][string]$X64Dir,
    [Parameter(Mandatory)][string]$Arm64Dir,
    [Parameter(Mandatory)][string]$OutDir,
    [switch]$TestSign,
    # Fourth part of the test bundle's version: a higher one installs over a
    # lower one. The Store bundle always has 0 there, as the Store requires.
    [ValidateRange(1, 65535)][int]$TestRevision = 1
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "msix-common.ps1")

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..")).Path
$tauri = Join-Path $root "src-tauri"
$sourceManifest = Join-Path $tauri "msix/Package.appxmanifest"

$pending = @(Get-PendingIdentity $sourceManifest)
if ($pending.Count -gt 0) {
    throw "Package.appxmanifest lacks the Partner Center identity: $($pending -join '; ')"
}
if (-not (Get-Command winapp -ErrorAction SilentlyContinue)) {
    throw "the winapp CLI is not on PATH (https://github.com/microsoft/WinAppCli)"
}

$conf = Get-Content -LiteralPath (Join-Path $tauri "tauri.conf.json") -Raw | ConvertFrom-Json
$versionPrefix = Get-StoreVersionPrefix $conf.version
$exeName = "$($conf.mainBinaryName).exe"
$manifestText = Get-Content -LiteralPath $sourceManifest -Raw
$unstamped = 'Version="0.0.0.0"'
if (-not $manifestText.Contains($unstamped)) { throw "Package.appxmanifest has no $unstamped to stamp" }
$publisher = ([xml]$manifestText).Package.Identity.Publisher

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
# RUNNER_TEMP only exists on a GitHub runner.
$tempRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$work = Join-Path $tempRoot "msix-work"
if (Test-Path -LiteralPath $work) { Remove-Item -LiteralPath $work -Recurse -Force }
New-Item -ItemType Directory -Path $work -Force | Out-Null

Add-Type -AssemblyName System.IO.Compression.FileSystem

# The manifest with `Version` in it, in a folder of its own under $work.
function New-StampedManifest([string]$Name, [string]$Version) {
    $folder = Join-Path $work $Name
    New-Item -ItemType Directory -Path $folder -Force | Out-Null
    $path = Join-Path $folder "Package.appxmanifest"
    $stamped = $manifestText.Replace($unstamped, ('Version="' + $Version + '"'))
    Set-Content -LiteralPath $path -Value $stamped -Encoding utf8 -NoNewline
    return $path
}

# Every logo the manifest names, in all scales and target sizes, made from
# the app icon and put in both layouts. A layout packed before starts clean.
function Add-Logos([string]$Manifest) {
    winapp manifest update-assets (Join-Path $tauri "icons/icon.png") --manifest $Manifest
    if ($LASTEXITCODE -ne 0) { throw "winapp manifest update-assets failed" }
    $assets = Join-Path (Split-Path $Manifest -Parent) "Assets"
    foreach ($layout in $X64Dir, $Arm64Dir) {
        $target = Join-Path $layout "Assets"
        if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Recurse -Force }
        Copy-Item -LiteralPath $assets -Destination $target -Recurse
    }
}

function Read-ZipText($Archive, [string]$EntryName) {
    $reader = [IO.StreamReader]::new($Archive.GetEntry($EntryName).Open())
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}

# The identity of one .msix, after checking the files every package must hold.
function Test-Package([string]$Path, [string]$Version) {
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
    $identity = ([xml]$xmlText).Package.Identity
    if ($identity.Version -ne $Version) { throw "$($name): version $($identity.Version), expected $Version" }
    Write-Host "::group::AppxManifest.xml of $name ($($names.Count) entries)"
    Write-Host $xmlText
    Write-Host "::endgroup::"
    return $identity
}

# A bundle must hold exactly the x64 and the ARM64 package, at `Version`,
# signed or not as expected.
function Test-Bundle([string]$Path, [string]$Version, [bool]$ExpectSigned) {
    $extracted = Join-Path $work ("verify-" + [IO.Path]::GetFileNameWithoutExtension($Path))
    New-Item -ItemType Directory -Path $extracted -Force | Out-Null
    $bundle = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        $signed = @($bundle.Entries | ForEach-Object FullName) -contains "AppxSignature.p7x"
        if ($signed -ne $ExpectSigned) { throw "$($Path): signed=$signed, expected $ExpectSigned" }
        $inner = @($bundle.Entries | Where-Object { $_.FullName -like "*.msix" })
        if ($inner.Count -ne 2) { throw "$($Path): expected 2 packages, found $($inner.Count)" }
        foreach ($entry in $inner) {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $extracted $entry.Name), $true)
        }
    } finally { $bundle.Dispose() }

    $architectures = @(Get-ChildItem -LiteralPath $extracted -Filter *.msix |
        ForEach-Object { (Test-Package $_.FullName $Version).ProcessorArchitecture })
    if ((($architectures | Sort-Object) -join ",") -ne "arm64,x64") {
        throw "$($Path): architectures are $($architectures -join ',')"
    }
}

function New-Bundle([string]$Manifest, [string]$Path, [string[]]$SigningArguments) {
    winapp pack $X64Dir $Arm64Dir --manifest $Manifest --output $Path @SigningArguments
    if ($LASTEXITCODE -ne 0) { throw "winapp pack failed for $(Split-Path $Path -Leaf)" }
}

# The certificate subject must equal the manifest Publisher. The key never
# leaves this run: only the public .cer is kept.
function New-TestSignedBundle([string]$Manifest, [string]$Path) {
    $certificate = New-SelfSignedCertificate -Type Custom -KeyUsage DigitalSignature -CertStoreLocation "Cert:\CurrentUser\My" -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}") -Subject $publisher -FriendlyName "EOLite sideload test" -NotAfter (Get-Date).AddDays(30)
    $pfx = Join-Path $work "sideload-test.pfx"
    $password = [guid]::NewGuid().ToString("N")
    try {
        Export-PfxCertificate -Cert $certificate -FilePath $pfx -Password (ConvertTo-SecureString $password -AsPlainText -Force) | Out-Null
        Export-Certificate -Cert $certificate -FilePath (Join-Path $OutDir "EOLite-sideload-test.cer") | Out-Null
        New-Bundle $Manifest $Path @("--cert", $pfx, "--cert-password", $password)
    } finally {
        Remove-Item -LiteralPath $pfx -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath ("Cert:\CurrentUser\My\" + $certificate.Thumbprint) -Force -ErrorAction SilentlyContinue
    }
}

$storeVersion = "$versionPrefix.0"
$storeManifest = New-StampedManifest "store" $storeVersion
Add-Logos $storeManifest
$storeBundle = Join-Path $OutDir "EOLite_${storeVersion}_x64_arm64_store-unsigned.msixbundle"
New-Bundle $storeManifest $storeBundle @("--no-sign")
Test-Bundle $storeBundle $storeVersion $false

if ($TestSign) {
    $testVersion = "$versionPrefix.$TestRevision"
    $testManifest = New-StampedManifest "test" $testVersion
    $testBundle = Join-Path $OutDir "EOLite_${testVersion}_x64_arm64_sideload-test.msixbundle"
    New-TestSignedBundle $testManifest $testBundle
    Test-Bundle $testBundle $testVersion $true
}

Get-ChildItem -LiteralPath $OutDir -File | Select-Object Name, @{N='Size(MB)';E={[math]::Round($_.Length/1MB,2)}}
