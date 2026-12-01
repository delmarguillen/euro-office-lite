# Creates a VHDX of SizeMB (64 by default), formats it NTFS, gives it the drive
# Letter and makes an empty folder small on it: the small disk of the real x2t
# save tests (EO_SMALL_DISK), which they fill.
# Usage: ci/small-disk-windows.ps1 -Vhd C:\path\small.vhdx [-SizeMB 64] [-Letter S]
param(
    [Parameter(Mandatory = $true)][string]$Vhd,
    [int]$SizeMB = 64,
    [string]$Letter = 'S'
)
$ErrorActionPreference = 'Stop'

$script = Join-Path $env:TEMP 'small-disk.diskpart'
@(
    "create vdisk file=`"$Vhd`" maximum=$SizeMB type=fixed"
    "select vdisk file=`"$Vhd`""
    'attach vdisk'
    'convert mbr'
    'create partition primary'
    'format fs=ntfs quick label=EOSMALL'
    "assign letter=$Letter"
) | Set-Content -Path $script -Encoding ascii

diskpart /s $script
if ($LASTEXITCODE -ne 0) { throw "diskpart failed with exit code $LASTEXITCODE" }

New-Item -ItemType Directory -Path "${Letter}:\small" -Force | Out-Null
Get-Volume -DriveLetter $Letter | Format-List DriveLetter, FileSystem, Size, SizeRemaining
