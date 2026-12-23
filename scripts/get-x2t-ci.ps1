# Downloads the x2t binaries for the Windows target being built from the
# 'dependencies' release.
param(
    [ValidateSet('x64', 'arm64')]
    [string]$Arch = 'x64'
)

$ErrorActionPreference = "Stop"

$targetDir = Join-Path $PSScriptRoot "..\src-tauri\binaries"
# X2T_RELEASE_REPO names another repository whose release to take, for a copy
# of this repository without one.
$repo = if ($env:X2T_RELEASE_REPO) { $env:X2T_RELEASE_REPO } else { $env:GITHUB_REPOSITORY }
$zipName = "x2t-binaries-windows-$Arch-10.0.0.169-own6.zip"
$tempZip = Join-Path $env:TEMP $zipName

if (Test-Path (Join-Path $targetDir "x2t.exe")) {
    Write-Host "x2t already present, skipping download"
    exit 0
}

# sha256 of each zip in the 'dependencies' release. A replaced asset must fail
# the build until its new digest is pinned here.
$pinnedSha256 = @{
    'x64'   = '10e8aff76ebe42b0f30cc16c38bb8fd38a8fe7e3f542fc3596d7bb80b1f57eea'
    'arm64' = 'd48f619dbb954408342f3a9859d9495164826d7b3c8370d8595c3c14f272daaa'
}
$expectedSha256 = $pinnedSha256[$Arch]

# A PENDING_ placeholder marks a zip whose digest is not pinned yet.
if ($expectedSha256.StartsWith('PENDING_')) {
    throw "sha256 for $zipName is still the placeholder $expectedSha256; pin the published digest in get-x2t-ci.ps1"
}

# Retry only the download (transient API/network errors); a checksum
# mismatch below is never retried.
Write-Host "Downloading x2t binaries from 'dependencies' release..."
$attempt = 1
$delay = 10
while ($true) {
    gh release download dependencies --repo $repo --pattern $zipName --output $tempZip --clobber
    if ($LASTEXITCODE -eq 0) { break }
    if ($attempt -ge 3) { throw "download of $zipName failed after $attempt attempts" }
    Write-Host "Download attempt $attempt failed; retrying in ${delay}s"
    Start-Sleep -Seconds $delay
    $attempt++
    $delay *= 2
}

$actualSha256 = (Get-FileHash $tempZip -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actualSha256 -ne $expectedSha256) {
    Remove-Item $tempZip -Force
    throw "sha256 mismatch for ${zipName}: expected $expectedSha256, actual $actualSha256"
}
Write-Host "sha256 verified for ${zipName}: $actualSha256"

if (-not (Test-Path $targetDir)) {
    New-Item -ItemType Directory -Path $targetDir -Force | Out-Null
}

Write-Host "Extracting to $targetDir..."
Expand-Archive -Path $tempZip -DestinationPath $targetDir -Force

$x2t = Join-Path $targetDir "x2t.exe"
if (-not (Test-Path $x2t)) {
    Write-Error "x2t binary not found after extraction"
    exit 1
}
# The installer ships binaries\x2t.exe; nothing uses this target-named copy.
$triple = @{ 'x64' = 'x86_64-pc-windows-msvc'; 'arm64' = 'aarch64-pc-windows-msvc' }[$Arch]
Copy-Item $x2t (Join-Path $targetDir "x2t-$triple.exe") -Force

$count = (Get-ChildItem $targetDir -Recurse -File).Count
Write-Host "x2t binaries ready: $count files in $targetDir"
