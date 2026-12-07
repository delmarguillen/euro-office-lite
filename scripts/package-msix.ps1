# DRAFT, never run. Packs the x64 and ARM64 layouts of stage-msix.ps1 into one
# .msixbundle with the winapp CLI, unsigned for the Microsoft Store, and checks
# what came out. -TestSign adds a second bundle signed with a certificate made
# for this run, for Add-AppxPackage on a test machine.
param(
    [Parameter(Mandatory)][string]$X64Dir,
    [Parameter(Mandatory)][string]$Arm64Dir,
    [Parameter(Mandatory)][string]$OutDir,
    # Fourth part of the version. The Store requires 0; a Dev Build passes the run
    # number so that a newer build installs over an older one.
    [ValidateRange(0, 65535)][int]$Revision = 0,
    [switch]$TestSign
)
$ErrorActionPreference = "Stop"

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$conf = Get-Content (Join-Path $root "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json
if ($conf.version -notmatch '^(\d+)\.(\d+)\.(\d+)') { throw "unexpected version '$($conf.version)' in tauri.conf.json" }
$version = "$($Matches[1]).$($Matches[2]).$($Matches[3]).$Revision"
$exeName = "$($conf.mainBinaryName).exe"

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$work = Join-Path $env:RUNNER_TEMP "msix-work"
if (Test-Path $work) { Remove-Item $work -Recurse -Force }
New-Item -ItemType Directory -Path $work -Force | Out-Null

$manifest = Join-Path $work "Package.appxmanifest"
$text = Get-Content (Join-Path $root "src-tauri\msix\Package.appxmanifest") -Raw
if ($text -match '__[A-Z_]+__') { throw 'Package.appxmanifest still has Partner Center placeholders' }
if (-not $text.Contains('Version="0.0.0.0"')) { throw 'Package.appxmanifest has no Version="0.0.0.0" to stamp' }
Set-Content $manifest -Value $text.Replace('Version="0.0.0.0"', ('Version="' + $version + '"')) -Encoding utf8 -NoNewline
$publisher = ([xml]$text).Package.Identity.Publisher

# Every logo the manifest names, in all scales and target sizes, from the app icon.
winapp manifest update-assets (Join-Path $root "src-tauri\icons\icon.png") --manifest $manifest
if ($LASTEXITCODE -ne 0) { throw "winapp manifest update-assets failed" }
foreach ($dir in $X64Dir, $Arm64Dir) {
    Copy-Item (Join-Path $work "Assets") (Join-Path $dir "Assets") -Recurse -Force
}

Add-Type -AssemblyName System.IO.Compression.FileSystem

function Test-Bundle([string]$Path, [bool]$ExpectSigned) {
    $tmp = Join-Path $work ("verify-" + [IO.Path]::GetFileNameWithoutExtension($Path))
    New-Item -ItemType Directory -Path $tmp -Force | Out-Null
    $zip = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        $names = @($zip.Entries | ForEach-Object FullName)
        if (($names -contains "AppxSignature.p7x") -ne $ExpectSigned) {
            throw "$($Path): signature expected=$ExpectSigned"
        }
        $inner = @($zip.Entries | Where-Object { $_.FullName -like "*.msix" })
        if ($inner.Count -ne 2) { throw "$($Path): expected 2 packages, found $($inner.Count)" }
        foreach ($entry in $inner) {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $tmp $entry.Name), $true)
        }
    } finally { $zip.Dispose() }

    $archs = @()
    foreach ($msix in Get-ChildItem $tmp -Filter *.msix) {
        $package = [IO.Compression.ZipFile]::OpenRead($msix.FullName)
        try {
            $names = @($package.Entries | ForEach-Object FullName)
            foreach ($needed in "AppxManifest.xml", "resources.pri", $exeName, "binaries/x2t.exe") {
                if ($names -notcontains $needed) { throw "$($msix.Name): $needed is missing" }
            }
            foreach ($logo in "StoreLogo", "Square150x150Logo", "Square44x44Logo") {
                if (-not ($names -like "Assets/$logo*")) { throw "$($msix.Name): no Assets/$logo*" }
            }
            $reader = [IO.StreamReader]::new($package.GetEntry("AppxManifest.xml").Open())
            try { $xmlText = $reader.ReadToEnd() } finally { $reader.Dispose() }
        } finally { $package.Dispose() }
        $identity = ([xml]$xmlText).Package.Identity
        if ($identity.Version -ne $version) { throw "$($msix.Name): version $($identity.Version), expected $version" }
        $archs += $identity.ProcessorArchitecture
        Write-Host "::group::AppxManifest.xml of $($msix.Name) ($($names.Count) entries)"
        Write-Host $xmlText
        Write-Host "::endgroup::"
    }
    if ((($archs | Sort-Object) -join ",") -ne "arm64,x64") { throw "$($Path): architectures are $($archs -join ',')" }
}

$bundle = Join-Path $OutDir ("EOLite_" + $version + "_x64_arm64_store-unsigned.msixbundle")
winapp pack $X64Dir $Arm64Dir --manifest $manifest --output $bundle --no-sign
if ($LASTEXITCODE -ne 0) { throw "winapp pack failed" }
Test-Bundle $bundle $false

if ($TestSign) {
    # The certificate subject must equal the manifest Publisher. The key never
    # leaves this run: only the public .cer is kept.
    $cert = New-SelfSignedCertificate -Type Custom -KeyUsage DigitalSignature -CertStoreLocation "Cert:\CurrentUser\My" -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}") -Subject $publisher -FriendlyName "EOLite sideload test" -NotAfter (Get-Date).AddDays(30)
    $pfx = Join-Path $work "sideload-test.pfx"
    $password = [guid]::NewGuid().ToString("N")
    try {
        Export-PfxCertificate -Cert $cert -FilePath $pfx -Password (ConvertTo-SecureString $password -AsPlainText -Force) | Out-Null
        Export-Certificate -Cert $cert -FilePath (Join-Path $OutDir "EOLite-sideload-test.cer") | Out-Null
        $testBundle = Join-Path $OutDir ("EOLite_" + $version + "_x64_arm64_sideload-test.msixbundle")
        winapp pack $X64Dir $Arm64Dir --manifest $manifest --output $testBundle --cert $pfx --cert-password $password
        if ($LASTEXITCODE -ne 0) { throw "winapp pack (test-signed) failed" }
        Test-Bundle $testBundle $true
    } finally {
        Remove-Item $pfx -Force -ErrorAction SilentlyContinue
        Remove-Item ("Cert:\CurrentUser\My\" + $cert.Thumbprint) -Force -ErrorAction SilentlyContinue
    }
}

Get-ChildItem $OutDir -File | Select-Object Name, @{N='Size(MB)';E={[math]::Round($_.Length/1MB,2)}}
