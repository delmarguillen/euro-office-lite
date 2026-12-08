# Tests of the MSIX scripts that need neither Windows nor the winapp CLI:
# the Store version, the Partner Center check and the layout stage-msix.ps1
# builds from a small made-up tree. Exits 1 when a check fails.
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "msix-common.ps1")

$script:failures = 0

function Assert-Equal($Expected, $Actual, [string]$What) {
    if ("$Expected" -ceq "$Actual") { return }
    Write-Host "FAIL $($What): expected '$Expected', got '$Actual'"
    $script:failures++
}

# The message of the error `Action` throws, or $null when it throws none.
function Get-Failure([scriptblock]$Action) {
    try { & $Action | Out-Null } catch { return $_.Exception.Message }
    return $null
}

function Assert-Fails([scriptblock]$Action, [string]$Pattern, [string]$What) {
    $message = Get-Failure $Action
    if ($null -ne $message -and $message -match $Pattern) { return }
    Write-Host "FAIL $($What): expected an error matching '$Pattern', got '$message'"
    $script:failures++
}

function New-TextFile([string]$Path, [string]$Content = "x") {
    New-Item -ItemType Directory -Path (Split-Path $Path -Parent) -Force | Out-Null
    Set-Content -LiteralPath $Path -Value $Content -NoNewline
}

$scratch = Join-Path ([IO.Path]::GetTempPath()) "eo-msix-test-$PID"
if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }

# --- Store version ---------------------------------------------------------
Assert-Equal "1.0.1805" (Get-StoreVersionPrefix "0.18.5-alpha") "alpha version"
Assert-Equal "1.1.1900" (Get-StoreVersionPrefix "0.19.0-beta") "beta version"
Assert-Equal "1.0.99" (Get-StoreVersionPrefix "0.0.99-alpha") "highest patch"
Assert-Equal "1.0.65535" (Get-StoreVersionPrefix "0.655.35-alpha") "highest build"
Assert-Fails { Get-StoreVersionPrefix "0.18.100-alpha" } "patch must be 99 or less" "patch over 99"
Assert-Fails { Get-StoreVersionPrefix "0.655.36-alpha" } "does not fit" "build over 65535"
foreach ($unmapped in "0.18.5", "1.0.0-alpha", "0.18.5-rc", "0.18-alpha", "0.18.5-alpha.1", "v0.18.5-alpha", "") {
    Assert-Fails { Get-StoreVersionPrefix $unmapped } "has no Store version" "unmapped version '$unmapped'"
}

# --- Partner Center identity -----------------------------------------------
$repoManifest = Join-Path $PSScriptRoot "../src-tauri/msix/Package.appxmanifest"
$manifestText = Get-Content -LiteralPath $repoManifest -Raw
$filled = $manifestText.Replace("__IDENTITY_NAME__", "Publisher.EOLite").Replace("__PUBLISHER__", "CN=00000000-0000-0000-0000-000000000000").Replace("__PUBLISHER_DISPLAY_NAME__", "Publisher")
$filledManifest = Join-Path $scratch "filled/Package.appxmanifest"
New-TextFile $filledManifest $filled
Assert-Equal 0 @(Get-PendingIdentity $filledManifest).Count "a filled manifest has nothing pending"
$halfManifest = Join-Path $scratch "half/Package.appxmanifest"
New-TextFile $halfManifest $filled.Replace('Publisher="CN=00000000-0000-0000-0000-000000000000"', 'Publisher="__PUBLISHER__"')
$pending = @(Get-PendingIdentity $halfManifest)
Assert-Equal 1 $pending.Count "one value pending"
Assert-Equal "__PUBLISHER__ (Partner Center > Product identity > Package/Identity/Publisher)" $pending[0] "the pending value is named"

# --- sideload test identity -------------------------------------------------
$test = ([xml](ConvertTo-SideloadTestManifest $manifestText)).Package
Assert-Equal "EOLite.SideloadTest" $test.Identity.Name "test package name"
Assert-Equal "CN=EOLite Sideload Test" $test.Identity.Publisher "test package publisher"
Assert-Equal "EOLite sideload test (not for distribution)" $test.Properties.PublisherDisplayName "test publisher display name"
Assert-Equal "EOLite (sideload test)" $test.Properties.DisplayName "test package display name"
Assert-Equal "EOLite (sideload test)" $test.Applications.Application.VisualElements.DisplayName "test tile name"
$testManifest = Join-Path $scratch "test/Package.appxmanifest"
New-TextFile $testManifest (ConvertTo-SideloadTestManifest $manifestText)
Assert-Equal 0 @(Get-PendingIdentity $testManifest).Count "the test identity leaves nothing pending"

# --- per-architecture manifests ----------------------------------------------
foreach ($architecture in "x64", "arm64") {
    $package = ([xml](New-PackageManifest $filled "1.0.1809.3" $architecture)).Package
    Assert-Equal "1.0.1809.3" $package.Identity.Version "$architecture manifest version"
    Assert-Equal $architecture $package.Identity.ProcessorArchitecture "$architecture manifest architecture"
    Assert-Equal $MsixMinVersion[$architecture] $package.Dependencies.TargetDeviceFamily.MinVersion "$architecture manifest MinVersion"
}
Assert-Equal "10.0.19041.0" $MsixMinVersion.x64 "x64 starts at Windows 10 2004"
Assert-Equal "10.0.22000.0" $MsixMinVersion.arm64 "ARM64 starts at Windows 11"
Assert-Equal $true (New-PackageManifest $filled "1.0.1809.0" "x64").Contains("MSIX manifest for the Microsoft Store build") "stamping keeps the comments"
Assert-Fails { New-PackageManifest $filled "1.0.1809.0" "x86" } "no minimum Windows version for architecture 'x86'" "an architecture without a minimum is refused"
$stamped = New-PackageManifest $filled "1.0.1809.0" "x64"
Assert-Fails { New-PackageManifest $stamped "1.0.1809.0" "x64" } "not 0.0.0.0 to stamp" "a stamped manifest is not stamped again"

# --- bundle manifest ---------------------------------------------------------
function New-BundleManifest([string]$Version, [string]$X64Min, [string]$Arm64Min, [string]$Arm64Version = $Version) {
    return @"
<?xml version="1.0" encoding="UTF-8"?>
<Bundle xmlns="http://schemas.microsoft.com/appx/2013/bundle" xmlns:b4="http://schemas.microsoft.com/appx/2018/bundle" SchemaVersion="5.0" IgnorableNamespaces="b4">
  <Identity Name="Publisher.EOLite" Publisher="CN=Publisher" Version="$Version" />
  <Packages>
    <Package Type="application" Version="$Version" Architecture="x64" FileName="EOLite_$($Version)_x64.msix" Offset="61" Size="100">
      <Resources><Resource Language="EN-US" /></Resources>
      <b4:Dependencies><b4:TargetDeviceFamily Name="Windows.Desktop" MinVersion="$X64Min" MaxVersionTested="10.0.26100.0" /></b4:Dependencies>
    </Package>
    <Package Type="application" Version="$Arm64Version" Architecture="arm64" FileName="EOLite_$($Version)_arm64.msix" Offset="200" Size="100">
      <Resources><Resource Language="EN-US" /></Resources>
      <b4:Dependencies><b4:TargetDeviceFamily Name="Windows.Desktop" MinVersion="$Arm64Min" MaxVersionTested="10.0.26100.0" /></b4:Dependencies>
    </Package>
  </Packages>
</Bundle>
"@
}
Assert-Equal 0 @(Get-BundleManifestProblems (New-BundleManifest "1.0.1809.0" "10.0.19041.0" "10.0.22000.0") "1.0.1809.0").Count "a bundle with a minimum per architecture is right"
$problems = @(Get-BundleManifestProblems (New-BundleManifest "1.0.1809.0" "10.0.19041.0" "10.0.19041.0") "1.0.1809.0")
Assert-Equal "arm64 package MinVersion '10.0.19041.0', expected 10.0.22000.0" ($problems -join '; ') "one minimum for both is a problem"
$problems = @(Get-BundleManifestProblems (New-BundleManifest "1.0.1809.0" "10.0.19041.0" "10.0.22000.0" "1.0.1809.1") "1.0.1809.0")
Assert-Equal "arm64 package version 1.0.1809.1, expected 1.0.1809.0" ($problems -join '; ') "a package at another version is a problem"
$x64Only = (New-BundleManifest "1.0.1809.0" "10.0.19041.0" "10.0.22000.0") -replace '(?s)<Package Type="application" Version="[^"]+" Architecture="arm64".*?</Package>', ''
$problems = @(Get-BundleManifestProblems $x64Only "1.0.1809.0")
Assert-Equal "application packages for 'x64', expected arm64,x64" ($problems -join '; ') "a bundle without ARM64 is a problem"

# --- stage-msix.ps1 --------------------------------------------------------
$tauri = Join-Path $scratch "src-tauri"
New-TextFile (Join-Path $tauri "tauri.conf.json") '{ "mainBinaryName": "app", "version": "0.18.5-alpha" }'
New-TextFile (Join-Path $tauri "tauri.windows.conf.json") @'
{ "bundle": { "resources": {
  "binaries/x2t.exe": "binaries/x2t.exe",
  "resources/DoctRenderer.config": "binaries/DoctRenderer.config",
  "binaries/fonts/*": "binaries/fonts/",
  "editors/sdkjs/word/*": "editors/sdkjs/word/"
} } }
'@
New-TextFile (Join-Path $tauri "target/x64/release/app.exe")
New-TextFile (Join-Path $tauri "binaries/x2t.exe")
New-TextFile (Join-Path $tauri "resources/DoctRenderer.config")
New-TextFile (Join-Path $tauri "binaries/fonts/A.ttf")
New-TextFile (Join-Path $tauri "binaries/fonts/B.ttf")
New-TextFile (Join-Path $tauri "binaries/fonts/nested/C.ttf")
New-TextFile (Join-Path $tauri "editors/sdkjs/word/sdk-all.js")
$stage = Join-Path $PSScriptRoot "stage-msix.ps1"
$layout = Join-Path $scratch "layout"

function Get-LayoutFiles {
    $prefix = (Resolve-Path -LiteralPath $layout).Path.Length + 1
    $files = Get-ChildItem -LiteralPath $layout -Recurse -File |
        ForEach-Object { $_.FullName.Substring($prefix).Replace('\', '/') }
    return ($files | Sort-Object) -join " "
}

& $stage -Target x64 -OutDir $layout -TauriDir $tauri -SkipJsCache | Out-Null
$expected = "app.exe binaries/DoctRenderer.config binaries/fonts/A.ttf binaries/fonts/B.ttf binaries/x2t.exe editors/sdkjs/word/sdk-all.js"
Assert-Equal $expected (Get-LayoutFiles) "the layout holds the exe and the resources, without subfolders of a pattern"

# A second run starts from an empty folder.
New-TextFile (Join-Path $layout "left-over.txt")
& $stage -Target x64 -OutDir $layout -TauriDir $tauri -SkipJsCache | Out-Null
Assert-Equal $expected (Get-LayoutFiles) "a second run leaves nothing of the first"

New-TextFile (Join-Path $tauri "editors/sdkjs/word/sdk-all.cache")
Assert-Fails { & $stage -Target x64 -OutDir $layout -TauriDir $tauri -SkipJsCache } "run-time files in the layout" "a stale V8 cache is refused"
Remove-Item -LiteralPath (Join-Path $tauri "editors/sdkjs/word/sdk-all.cache")

# The arm64 build gives Tauri tauri.windows-arm64.conf.json, whose null removes
# a resource its native x2t does not have.
New-TextFile (Join-Path $tauri "tauri.windows-arm64.conf.json") '{ "bundle": { "resources": { "binaries/vcruntime140_1.dll": null } } }'
$windowsConf = Join-Path $tauri "tauri.windows.conf.json"
$withoutRuntime = Get-Content -LiteralPath $windowsConf -Raw
$withRuntime = $withoutRuntime.Replace('"binaries/x2t.exe": "binaries/x2t.exe",', '"binaries/x2t.exe": "binaries/x2t.exe", "binaries/vcruntime140_1.dll": "binaries/vcruntime140_1.dll",')
New-TextFile $windowsConf $withRuntime
New-TextFile (Join-Path $tauri "target/aarch64-pc-windows-msvc/release/app.exe")
& $stage -Target aarch64-pc-windows-msvc -OutDir $layout -TauriDir $tauri -SkipJsCache | Out-Null
Assert-Equal $expected (Get-LayoutFiles) "the arm64 layout leaves out the resources its override removes"
Assert-Fails { & $stage -Target x64 -OutDir $layout -TauriDir $tauri -SkipJsCache } "resource missing: binaries/vcruntime140_1.dll" "the x64 layout still needs them"
New-TextFile $windowsConf $withoutRuntime

Remove-Item -LiteralPath (Join-Path $tauri "resources/DoctRenderer.config")
Assert-Fails { & $stage -Target x64 -OutDir $layout -TauriDir $tauri -SkipJsCache } "resource missing: resources/DoctRenderer.config" "a missing resource is refused"
Assert-Fails { & $stage -Target arm64 -OutDir $layout -TauriDir $tauri -SkipJsCache } "main executable not found" "a target that was not built is refused"

# --- package-msix.ps1 ------------------------------------------------------
$package = Join-Path $PSScriptRoot "package-msix.ps1"
if (@(Get-PendingIdentity $repoManifest).Count -gt 0) {
    Assert-Fails { & $package -Kind Store -X64Dir $layout -Arm64Dir $layout -OutDir (Join-Path $scratch "out") } "lacks the Partner Center identity: __IDENTITY_NAME__" "the Store bundle without the Partner Center values is refused"
}
# The test bundle needs no Partner Center value: without winapp it stops at the CLI.
if (-not (Get-Command winapp -ErrorAction SilentlyContinue)) {
    Assert-Fails { & $package -Kind SideloadTest -X64Dir $layout -Arm64Dir $layout -OutDir (Join-Path $scratch "out") } "winapp CLI is not on PATH" "the test bundle goes past the identity check"
}

Remove-Item -LiteralPath $scratch -Recurse -Force
if ($script:failures -gt 0) {
    Write-Host "$($script:failures) check(s) failed"
    exit 1
}
Write-Host "MSIX script tests passed"
