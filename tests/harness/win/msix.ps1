# msix.ps1 -Packages DIR -Certificate FILE -Inputs DIR -Out DIR [-Cases LIST] [-ClearDesktop]
#
# Installs the .msix for this machine's architecture out of DIR, signed with
# a test certificate (the sideload test packages of
# scripts/package-msix.ps1), runs harness cases against the
# installed package with run.ps1, and then checks what only a package has:
# the package identity in the app log, an install folder nothing wrote to,
# and the app's data in the package's own folder, none outside it.
# Trusts the certificate for the whole machine and installs for this user:
# for a machine thrown away after the run. Writes OUT\msix.json and the
# result.json of the cases in OUT\cases.
# Exit status: 0 every case and check ok, 1 one not ok, 2 the package could
# not be installed or the harness could not run.
param(
    [Parameter(Mandatory)][string]$Packages,
    [Parameter(Mandatory)][string]$Certificate,
    [Parameter(Mandatory)][string]$Inputs,
    [Parameter(Mandatory)][string]$Out,
    [string]$Cases = 'docx-export-pdf docx-edit-save',
    [switch]$ClearDesktop
)

$ErrorActionPreference = 'Stop'
# Started from PowerShell 7, the module path lists its modules first, and
# Windows PowerShell then loads none of its own of the same name (the Cert:
# drive of Microsoft.PowerShell.Security). The machine's path has only its own.
$env:PSModulePath = [Environment]::GetEnvironmentVariable('PSModulePath', 'Machine')
. (Join-Path $PSScriptRoot 'lib.ps1')

# The Identity element of the AppxManifest.xml of a package.
function Get-PackageIdentity([string]$path) {
    $archive = [System.IO.Compression.ZipFile]::OpenRead($path)
    try {
        $entry = $archive.GetEntry('AppxManifest.xml')
        if (-not $entry) { Stop-Harness ($path + ' has no AppxManifest.xml') }
        $reader = New-Object System.IO.StreamReader($entry.Open())
        try { $text = $reader.ReadToEnd() } finally { $reader.Dispose() }
    } finally {
        $archive.Dispose()
    }
    return ([xml]$text).Package.Identity
}

# The one package in FOLDER whose architecture is ARCHITECTURE (x64, arm64).
function Find-Package([string]$folder, [string]$architecture) {
    $all = @(Get-ChildItem -LiteralPath $folder -Recurse -Filter '*.msix')
    $matching = @($all | Where-Object { (Get-PackageIdentity $_.FullName).ProcessorArchitecture -eq $architecture })
    if ($matching.Count -ne 1) {
        Stop-Harness ('{0} holds {1} .msix, {2} of them for {3}: one is needed' -f $folder, $all.Count, $matching.Count, $architecture)
    }
    return $matching[0].FullName
}

# The [ActivityId] of a failed deployment names its log: printed to stderr.
function Write-DeploymentLog([string]$message) {
    $found = [regex]::Match($message, '\[ActivityId\]\s*([0-9a-fA-F-]{36})')
    if (-not $found.Success) { return }
    $records = @(Get-AppPackageLog -ActivityID $found.Groups[1].Value -ErrorAction SilentlyContinue)
    foreach ($record in $records) { Write-Log ('deployment log: ' + $record.Message) }
}

# Trusts a certificate for the whole machine, with .NET and no PowerShell
# provider: a package signed with it then installs.
function Add-TrustedPeople([string]$path) {
    $certificate = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2($path)
    $store = New-Object System.Security.Cryptography.X509Certificates.X509Store('TrustedPeople', 'LocalMachine')
    $store.Open('ReadWrite')
    try { $store.Add($certificate) } finally { $store.Close() }
    Write-Log ('trusted ' + $certificate.Subject + ' ' + $certificate.Thumbprint)
}

function Install-SideloadPackage([string]$package, [string]$certificate) {
    foreach ($path in $package, $certificate) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { Stop-Harness ('no file ' + $path) }
    }
    Add-TrustedPeople $certificate
    try {
        Add-AppxPackage -Path $package
    } catch {
        Write-Log ('Add-AppxPackage failed: ' + $_.Exception.Message)
        Write-DeploymentLog $_.Exception.Message
        Stop-Harness 'the package could not be installed'
    }
}

# The architecture of the package for this machine, as a manifest names it.
function Get-MachineArchitecture {
    $names = @{ 'AMD64' = 'x64'; 'ARM64' = 'arm64' }
    return $names[$env:PROCESSOR_ARCHITECTURE]
}

# Every file and folder of the install, with size and time of last write, so
# two snapshots differ when anything was written there.
function Get-InstallSnapshot([string]$folder) {
    $prefix = $folder.TrimEnd('\').Length + 1
    $lines = @(Get-ChildItem -LiteralPath $folder -Recurse -Force | ForEach-Object {
        $relative = $_.FullName.Substring($prefix)
        if ($_.PSIsContainer) { return ('dir ' + $relative) }
        return ('file ' + $_.Length + ' ' + $_.LastWriteTimeUtc.Ticks + ' ' + $relative)
    })
    [Array]::Sort($lines, [StringComparer]::Ordinal)
    return $lines
}

# Runs run.ps1 in a child process on this console and returns its exit status.
function Invoke-Cases([string]$cases, [string]$inputs, [string]$out, [bool]$clearDesktop) {
    $script = Join-Path $PSScriptRoot 'run.ps1'
    $arguments = '-NoProfile -ExecutionPolicy Bypass -File "{0}" "{1}" -Inputs "{2}" -Out "{3}"' -f $script, $cases, $inputs, $out
    if ($clearDesktop) { $arguments += ' -ClearDesktop' }
    $child = Start-Process powershell -ArgumentList $arguments -NoNewWindow -PassThru
    # Reading the handle now keeps the exit code readable after the end.
    $null = $child.Handle
    $child.WaitForExit()
    return $child.ExitCode
}

$checks = New-Object System.Collections.ArrayList

function Add-Check([string]$name, [bool]$ok, [string]$detail) {
    $line = '{"name": ' + (ConvertTo-JsonString $name) + ', "ok": ' + $ok.ToString().ToLower() + ', "detail": ' + (ConvertTo-JsonString $detail) + '}'
    [void]$checks.Add($line)
    $mark = 'not ok'
    if ($ok) { $mark = 'ok' }
    Write-Log ('check ' + $name + ': ' + $mark + ' - ' + $detail)
}

# Each instance logs packaged=<family> when it starts (main.rs).
function Test-IdentityInLogs([string]$family) {
    $root = Get-TempRoot
    $logs = @()
    if (Test-Path -LiteralPath $root) { $logs = @(Get-ChildItem -LiteralPath $root -Filter 'js-debug-*.log') }
    $marked = @($logs | Where-Object { (Read-SharedText $_.FullName).Contains('[STARTUP] packaged=' + $family) })
    $detail = '{0} of {1} logs in {2} have packaged={3}' -f $marked.Count, $logs.Count, $root, $family
    Add-Check 'package identity in the log' (($logs.Count -gt 0) -and ($marked.Count -eq $logs.Count)) $detail
}

function Test-InstallUnchanged([string[]]$before, [string[]]$after) {
    $changes = @(Compare-Object -ReferenceObject $before -DifferenceObject $after | ForEach-Object {
        $side = 'gone'
        if ($_.SideIndicator -eq '=>') { $side = 'new' }
        $side + ' ' + $_.InputObject
    })
    $detail = ('{0} entries, {1} changed' -f $after.Count, $changes.Count)
    if ($changes.Count -gt 0) { $detail += ': ' + (($changes | Select-Object -First 20) -join '; ') }
    Add-Check 'nothing written in the install folder' ($changes.Count -eq 0) $detail
}

# The V8 caches stage-msix.ps1 made, read by every PDF export.
function Test-JsCaches([string]$install) {
    $sdkjs = Join-Path (Join-Path $install 'editors') 'sdkjs'
    $found = @(Get-ChildItem -LiteralPath $sdkjs -Recurse -Filter '*.cache' -ErrorAction SilentlyContinue)
    $editors = @($found | ForEach-Object { $_.Directory.Name } | Sort-Object -Unique)
    $missing = @('cell', 'slide', 'word' | Where-Object { $editors -notcontains $_ })
    Add-Check 'V8 caches in the package' ($missing.Count -eq 0) ('caches for ' + ($editors -join ',') + '; missing ' + ($missing -join ','))
}

# Settings, caches and temporary files in the package's folder.
function Test-PackageData {
    $data = Get-PackageDataDir
    $local = Join-Path (Join-Path (Join-Path $data 'LocalCache') 'Local') $StoreIdentifier
    foreach ($folder in (Get-ConfigDir), $local, (Get-TempRoot)) {
        Add-Check ('data in ' + $folder.Substring($data.Length + 1)) (Test-Path -LiteralPath $folder -PathType Container) $folder
    }
}

# A packaged app's writes to AppData never reach the real folders of either
# identifier: on a clean machine none of them exists.
function Test-NothingOutside {
    foreach ($base in $env:APPDATA, $env:LOCALAPPDATA) {
        foreach ($identifier in $AppIdentifier, $StoreIdentifier) {
            $folder = Join-Path $base $identifier
            Add-Check ('nothing in ' + $folder) (-not (Test-Path -LiteralPath $folder)) $folder
        }
    }
}

function Write-MsixResult([string]$file, $package, [int]$casesExit) {
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add('{')
    $lines.Add('  "package": ' + (ConvertTo-JsonString $package.PackageFullName) + ',')
    $lines.Add('  "family": ' + (ConvertTo-JsonString $package.PackageFamilyName) + ',')
    $lines.Add('  "architecture": ' + (ConvertTo-JsonString ([string]$package.Architecture)) + ',')
    $lines.Add('  "install_location": ' + (ConvertTo-JsonString $package.InstallLocation) + ',')
    $lines.Add('  "cases_exit": ' + $casesExit + ',')
    $lines.Add('  "checks": [')
    $last = $checks.Count - 1
    for ($index = 0; $index -le $last; $index++) {
        $comma = ','
        if ($index -eq $last) { $comma = '' }
        $lines.Add('    ' + $checks[$index] + $comma)
    }
    $lines.Add('  ]')
    $lines.Add('}')
    $text = ($lines.ToArray() -join [string][char]10) + [string][char]10
    [System.IO.File]::WriteAllText($file, $text, (New-Object System.Text.UTF8Encoding($false)))
}

if (-not (Test-Windows)) { Stop-Harness 'msix.ps1 installs a Windows package: run it on Windows' }
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = Resolve-FullPath $Out

$wanted = Get-MachineArchitecture
$file = Find-Package $Packages $wanted
$name = (Get-PackageIdentity $file).Name
Write-Log ('package for ' + $wanted + ': ' + $file)
Install-SideloadPackage $file $Certificate
$package = @(Get-AppxPackage -Name $name)
if ($package.Count -ne 1) { Stop-Harness ('Get-AppxPackage -Name ' + $name + ' gives ' + $package.Count + ' packages') }
$package = $package[0]
Write-Log ('installed ' + $package.PackageFullName + ' in ' + $package.InstallLocation)
Add-Check 'architecture of this machine' ([string]$package.Architecture -eq $wanted) ('installed ' + $package.Architecture + ', machine ' + $env:PROCESSOR_ARCHITECTURE)

$env:HARNESS_PACKAGE = $package.PackageFamilyName
$env:HARNESS_APP_EXE = Join-Path $package.InstallLocation ($AppName + '.exe')
$before = Get-InstallSnapshot $package.InstallLocation
$casesExit = Invoke-Cases $Cases $Inputs (Join-Path $Out 'cases') $ClearDesktop.IsPresent
Write-Log ('run.ps1 exit status ' + $casesExit)
if ($casesExit -eq 2) {
    Write-MsixResult (Join-Path $Out 'msix.json') $package $casesExit
    exit 2
}

Test-IdentityInLogs $package.PackageFamilyName
Test-InstallUnchanged $before (Get-InstallSnapshot $package.InstallLocation)
Test-JsCaches $package.InstallLocation
Test-PackageData
Test-NothingOutside
Write-MsixResult (Join-Path $Out 'msix.json') $package $casesExit

$failed = @($checks | Where-Object { $_.Contains('"ok": false') })
if ($casesExit -ne 0 -or $failed.Count -gt 0) { exit 1 }
exit 0
