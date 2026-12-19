# upgrade.ps1 -To FILE [-From FILE | -FromRelease TAG] [-FromId ID] [-ToId ID]
#             [-Rounds 'ROUND...'] [-ResetState] [-ClearDesktop] [-Out DIR]
#
# Installs an earlier version of the app with its NSIS installer, leaves user
# state with it (three recent files, a document to recover and a settings
# file), runs the new installer over it without uninstalling, and checks with
# the new version that the state is still there. Writes OUT\ROUND\upgrade.json
# for each round, with the schema upgrade.sh writes.
#
# -From is the installer of the earlier version; without it the asset of the
# release -FromRelease names (v0.18.6-alpha by default) is downloaded and
# checked against its digest (fetch_release.py). -FromId and -ToId are the
# identifiers of the two versions, whose folders hold the state: the same
# unless the new version changes it.
#
# -Rounds lists the rounds, each a whole run from the earlier version: "keep"
# (the default) is the test itself. "lose-recent", "lose-recover" and
# "lose-setting" remove that part of the state between the two installs, as a
# migration that loses it would; such a round is ok only when the checks of
# that part fail and the others pass.
# -ResetState removes the state of both identifiers before each round, and
# -ClearDesktop clears the desktop as in run.ps1: both for a machine that is
# thrown away after the run.
# Exit status: 0 every check of every round went as expected, 1 some did not,
# 2 the test could not run.
param(
    [string]$To,
    [string]$From,
    [string]$FromRelease = 'v0.18.6-alpha',
    [string]$FromId = 'org.euro-office.lite',
    [string]$ToId,
    [string]$Rounds = 'keep',
    [switch]$ResetState,
    [switch]$ClearDesktop,
    [string]$Out
)

$ErrorActionPreference = 'Stop'

# run.ps1 has parameters of its own, and dot-sourcing it sets them here too:
# the ones of this script are kept apart first.
$Upgrade = @{
    To = $To
    From = $From
    FromRelease = $FromRelease
    FromId = $FromId
    ToId = $ToId
    Rounds = @($Rounds -split '\s+' | Where-Object { $_ })
    ResetState = $ResetState.IsPresent
    ClearDesktop = $ClearDesktop.IsPresent
    Out = $Out
    # The round under way: its folder, the part of the state it removes, its checks.
    RoundOut = ''
    Lose = ''
    Checks = New-Object System.Collections.ArrayList
    Unexpected = 0
    OldSha = ''
    Exe = ''
    # What runs the Python helpers of the harness.
    Python = ''
    FailedRounds = @()
}

. (Join-Path $PSScriptRoot 'run.ps1')

$UpgradeUsage = "usage: upgrade.ps1 -To FILE [-From FILE | -FromRelease TAG] [-FromId ID] [-ToId ID] [-Rounds 'keep lose-recent lose-recover lose-setting'] [-ResetState] [-ClearDesktop] [-Out DIR]"
$KnownRounds = 'keep', 'lose-recent', 'lose-recover', 'lose-setting'

# The word typed into the document that is killed, looked for after Recover.
$Typed = 'Harness75upgrade'
$RecentPattern = '\[RECENT\] editor list sent: entries=(\d+)'
$ReplayPattern = '\[RECOVER\] replay n=(\d+)'
# A settings file of the config folder, as the Settings panel writes it.
$SettingFile = 'default-folders.json'

# --- where a version keeps its state: one folder per identifier -------------------

function Get-ConfigDirOf([string]$identifier) {
    return (Join-Path $env:APPDATA $identifier)
}

# Every folder a version with that identifier writes to.
function Get-StateDirsOf([string]$identifier) {
    return @((Get-ConfigDirOf $identifier), (Join-Path $env:LOCALAPPDATA $identifier))
}

# Where versions before 0.18.6 kept their logs and the folders of their instances.
function Get-LegacyTempRoot {
    return (Join-Path ([System.IO.Path]::GetTempPath()) 'euro-office-lite')
}

function Get-AllStateDirs {
    $dirs = @(Get-StateDirsOf $Upgrade.FromId) + @(Get-StateDirsOf $Upgrade.ToId) + @(Get-LegacyTempRoot)
    return @($dirs | Select-Object -Unique)
}

# The folders the js-debug log of an instance can be in: tmp in the cache
# folder of any identifier, and the folder earlier versions had in %TEMP%.
function Get-LogFolders {
    $folders = @(Get-LegacyTempRoot)
    foreach ($app in @(Get-ChildItem -LiteralPath $env:LOCALAPPDATA -Directory -ErrorAction SilentlyContinue)) {
        $folders += (Join-Path $app.FullName 'tmp')
    }
    return $folders
}

# Replaces the one of lib.ps1: the log of an instance is found by its pid in
# whatever folder its version keeps it, with no identifier in the search.
function Find-InstanceLog([int]$processId) {
    $name = 'js-debug-*-{0}.log' -f $processId
    $logs = @()
    foreach ($folder in (Get-LogFolders)) {
        if (-not (Test-Path -LiteralPath $folder -PathType Container)) { continue }
        $logs += @(Get-ChildItem -LiteralPath $folder -Filter $name -ErrorAction SilentlyContinue)
    }
    return (Select-InstanceLog $logs $processId)
}

# Whether a file is in the local AppData of the user and not in %TEMP%,
# which is inside it: 0.18.6 moved the logs to the cache folder of the app.
function Test-InUserCache([string]$path) {
    if (-not $path) { return $false }
    $temp = [System.IO.Path]::GetTempPath().TrimEnd('\') + '\'
    if ($path.StartsWith($temp, [System.StringComparison]::OrdinalIgnoreCase)) { return $false }
    $cache = $env:LOCALAPPDATA.TrimEnd('\') + '\'
    return $path.StartsWith($cache, [System.StringComparison]::OrdinalIgnoreCase)
}

function Get-ReleaseAssetPattern {
    if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { return '_arm64-setup\.exe$' }
    return '_x64-setup\.exe$'
}

# --- preparing ------------------------------------------------------------------

# An identifier names folders that -ResetState removes: it must be a plain name.
function Test-Identifier([string]$identifier) {
    return [regex]::IsMatch($identifier, '^[A-Za-z0-9][A-Za-z0-9._-]*$')
}

function Confirm-Arguments {
    if (-not $Upgrade.To) { Stop-Harness $UpgradeUsage }
    if (-not $Upgrade.ToId) { $Upgrade.ToId = $Upgrade.FromId }
    foreach ($identifier in $Upgrade.FromId, $Upgrade.ToId) {
        if (-not (Test-Identifier $identifier)) { Stop-Harness ("not an identifier: '" + $identifier + "'") }
    }
    if ($Upgrade.Rounds.Count -eq 0) { Stop-Harness $UpgradeUsage }
    foreach ($round in $Upgrade.Rounds) {
        if ($KnownRounds -notcontains $round) { Stop-Harness ('unknown round ' + $round) }
    }
    if (-not (Test-Path -LiteralPath $Upgrade.To -PathType Leaf)) { Stop-Harness ('no installer at ' + $Upgrade.To) }
    $Upgrade.To = (Get-Item -LiteralPath $Upgrade.To).FullName
    if (-not $Upgrade.Out) { $Upgrade.Out = (Get-DefaultOut).Replace('run-', 'upgrade-') }
    $Upgrade.Out = Resolve-FullPath $Upgrade.Out
}

function Test-StateFree {
    $running = @(Get-AppProcessIds)
    if ($running.Count -gt 0) { Stop-Harness ('the app is already running (pids ' + ($running -join ' ') + ')') }
    $found = @(Get-AllStateDirs | Where-Object { Test-Path -LiteralPath $_ })
    if ($found.Count -eq 0) { return }
    if (-not $Upgrade.ResetState) {
        Stop-Harness ('the app has state here: save it with backup.ps1 and pass -ResetState. Found: ' + ($found -join ' '))
    }
    Wait-OwnBrowserGone
    foreach ($dir in $found) {
        Write-Log ('removing ' + $dir)
        Remove-Item -LiteralPath $dir -Recurse -Force
    }
}

# Sets From to the installer of the earlier version, downloading it when only
# its release is named.
function Resolve-From {
    if ($Upgrade.From) {
        if (-not (Test-Path -LiteralPath $Upgrade.From -PathType Leaf)) { Stop-Harness ('no installer at ' + $Upgrade.From) }
        $Upgrade.From = (Get-Item -LiteralPath $Upgrade.From).FullName
        return
    }
    if ($env:HARNESS_MODE -eq 'release') { Stop-Harness 'official upgrades require -From' }
    # fetch_release.py says what it downloaded on standard error, which 5.1
    # turns into an error that stops the script.
    $ErrorActionPreference = 'Continue'
    $python = Find-Python
    if (-not $python) { Stop-Harness 'no Python to download the earlier release: give its installer with -From' }
    $script = Join-Path $HarnessDir 'fetch_release.py'
    $folder = Join-Path $Upgrade.Out 'previous'
    $path = & $python -I $script $Upgrade.FromRelease (Get-ReleaseAssetPattern) $folder
    if ($LASTEXITCODE -ne 0 -or -not $path) { Stop-Harness ('the release ' + $Upgrade.FromRelease + ' could not be downloaded') }
    $Upgrade.From = [string]@($path)[-1]
}

# The three documents of a round: two that are only opened, one that is killed.
function New-Documents($options) {
    $folder = Join-Path $Upgrade.RoundOut 'documents'
    New-Item -ItemType Directory -Force -Path $folder | Out-Null
    $script = Join-Path (Join-Path $HarnessDir 'gen') 'mkdocx.py'
    $documents = @{}
    foreach ($name in 'recent-a', 'recent-b', 'killed') {
        $path = Join-Path $folder ($name + '.docx')
        & $options.Python -I $script $path 2 | Out-Host
        if ($LASTEXITCODE -ne 0) { Stop-Harness 'gen/mkdocx.py failed' }
        $documents[$name] = $path
    }
    return $documents
}

# The sha256 of the app exe inside an NSIS installer, read with 7-Zip, or
# nothing when the machine has no 7z or it does not find the exe.
function Get-InstallerExeSha256([string]$installer) {
    $tool = Get-Command 7z -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $tool) { return '' }
    # What 7z writes to standard error must not stop the script.
    $ErrorActionPreference = 'Continue'
    $folder = Join-Path $Upgrade.RoundOut 'unpacked'
    if (Test-Path -LiteralPath $folder) { Remove-Item -LiteralPath $folder -Recurse -Force }
    & $tool.Source e $installer ('-o' + $folder) ($AppName + '.exe') -y | Out-Null
    return (Get-Sha256 (Join-Path $folder ($AppName + '.exe')))
}

# --- one app at a time: a run of run.ps1 without a case -----------------------------

# What the functions of run.ps1 need to drive a document.
function New-DocumentRun([string]$name, [string]$doc) {
    $run = New-Run $name
    $run.Dir = Split-Path -Parent $doc
    $run.Doc = $doc
    $run.ShaBefore = Get-Sha256 $doc
    $run.Case = @{ keys_before = 'ctrl+End'; type = (' ' + $Typed) }
    return $run
}

# Starts the app on the document of RUN, or with none, and waits for its window.
function Start-RunApp($run, [bool]$withDocument) {
    if ($withDocument) {
        $run.ProcessId = Start-App $Upgrade.Exe $run.Doc
    } else {
        $run.ProcessId = Start-AppEmpty $Upgrade.Exe $run.Dir
    }
    return (Wait-Until 60 { Test-MainWindow $run.ProcessId })
}

function Save-RunLog($run, [string]$name) {
    $log = Find-InstanceLog $run.ProcessId
    if ($log) { Copy-Item -LiteralPath $log -Destination (Join-Path $Upgrade.RoundOut $name) -Force }
}

# --- leaving state with the earlier version ----------------------------------------

function Set-SeededSetting {
    $dir = Get-ConfigDirOf $Upgrade.FromId
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $folder = (Join-Path $Upgrade.RoundOut 'documents').Replace('\', '\\')
    $text = '{"documents": "' + $folder + '", "templates": null}'
    [System.IO.File]::WriteAllText((Join-Path $dir $SettingFile), $text, (New-Object System.Text.UTF8Encoding($false)))
}

# Opens a document with the earlier version and closes it, so the app records
# it as a recent file.
function Add-RecentFile([string]$doc) {
    $name = [System.IO.Path]::GetFileNameWithoutExtension($doc)
    $run = New-DocumentRun $name $doc
    if (-not (Start-RunApp $run $true)) { Stop-Harness ('the earlier version did not start on ' + $name) }
    if ((Wait-Open $run 120) -ne 'ready') { Stop-Harness ('the earlier version did not open ' + $name + ': ' + $run.Detail) }
    Start-Sleep -Seconds 3
    Save-RunLog $run ('old-' + $name + '.log')
    $closed = Close-App $run.ProcessId
    if ($closed -ne 'closed') { Stop-Harness ('the earlier version did not close by itself (' + $closed + ')') }
}

# Opens the third document, types into it, waits for the app to record the
# change and kills the app: it is then a recent file and a document to recover.
function Add-KilledDocument([string]$doc) {
    $run = New-DocumentRun 'killed' $doc
    if (-not (Start-RunApp $run $true)) { Stop-Harness 'the earlier version did not start on killed.docx' }
    if ((Wait-Open $run 120) -ne 'ready') { Stop-Harness ('the earlier version did not open killed.docx: ' + $run.Detail) }
    Start-Sleep -Seconds 3
    $began = Wait-Until 10 { (Get-LogValue $run.Log $SessionPattern) -ne '' }
    if (-not $began) { Stop-Harness 'the earlier version began no recovery session' }
    $session = Get-LogValue $run.Log $SessionPattern
    $folder = Join-Path (Join-Path (Get-ConfigDirOf $Upgrade.FromId) 'recover') $session
    $changes = Join-Path (Join-Path $folder 'changes') 'changes0.json'
    if (-not (Edit-Document $run)) { Stop-Harness ('the window of the earlier version did not come to the foreground: ' + (Get-ForegroundDescription)) }
    $recorded = Wait-Until $RecoveryWaitSeconds { Test-HasContent $changes }
    if (-not $recorded) { Stop-Harness ('the earlier version recorded no change in ' + $changes) }
    Wait-StableFile $changes
    Write-Log ('earlier version, recovery session {0}: {1} bytes of changes' -f $session, (Get-FileLength $changes))
    Write-Log ('earlier version, recent files: entries=' + (Get-LogValue $run.Log $RecentPattern))
    Save-RunLog $run 'old-killed.log'
    Stop-AppAbruptly $run.ProcessId
    [void](Wait-Until 10 { -not (Test-ProcessAlive $run.ProcessId) })
}

# --- losing a part of the state, as a bad migration would ---------------------------

function Remove-LostState($documents) {
    if (-not $Upgrade.Lose) { return }
    $dir = Get-ConfigDirOf $Upgrade.FromId
    $names = @{ recent = 'recent-files.json'; recover = 'recover'; setting = $SettingFile }
    $path = Join-Path $dir $names[$Upgrade.Lose]
    if ($env:HARNESS_MODE -eq 'release') {
        if (-not (Test-Path -LiteralPath $path)) { Stop-Harness 'state missing before loss' }
        if ($Upgrade.Lose -eq 'recent') {
            $script = Join-Path $HarnessDir 'recent_kept.py'
            & $Upgrade.Python -I $script $path $documents['recent-a'] $documents['recent-b'] $documents['killed'] | Out-Null
            if ($LASTEXITCODE -ne 0) { Stop-Harness 'recent files were not seeded' }
        }
    }
    if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Recurse -Force }
    if (Test-Path -LiteralPath $path) { Stop-Harness 'state still present after removal' }
    Write-Log ('removed the ' + $Upgrade.Lose + ' part of the state of ' + $Upgrade.FromId)
}

# --- checks ---------------------------------------------------------------------

# The checks that must fail when a part of the state was removed.
function Get-ChecksLostWith([string]$part) {
    if ($part -eq 'recent') { return @('recent-kept') }
    if ($part -eq 'recover') { return @('recover-offered', 'recover-text') }
    if ($part -eq 'setting') { return @('setting-kept') }
    return @()
}

function Add-Check([string]$name, [bool]$ok, [string]$detail) {
    $expected = -not ((Get-ChecksLostWith $Upgrade.Lose) -contains $name)
    if ($ok -ne $expected) { $Upgrade.Unexpected++ }
    $fields = @(
        ('"check": ' + (ConvertTo-JsonString $name)),
        ('"ok": ' + $ok.ToString().ToLowerInvariant()),
        ('"expected_ok": ' + $expected.ToString().ToLowerInvariant()),
        ('"detail": ' + (ConvertTo-JsonString $detail))
    )
    [void]$Upgrade.Checks.Add('{' + ($fields -join ', ') + '}')
    Write-Log ('{0}: ok={1} expected={2}: {3}' -f $name, $ok, $expected, $detail)
}

# With 7-Zip the installed exe must be the one inside the new installer;
# without it, at least another one than the earlier version had.
function Test-BinaryIsNew {
    $have = Get-InstalledSha256
    $want = Get-InstallerExeSha256 $Upgrade.To
    if ($want) {
        $ok = ($have -eq $want) -and ($have -ne $Upgrade.OldSha)
        Add-Check 'binary-is-new' $ok ('installed {0}, new installer {1}, earlier version {2}' -f $have, $want, $Upgrade.OldSha)
        return
    }
    $ok = ($have -ne '') -and ($have -ne $Upgrade.OldSha)
    Add-Check 'binary-is-new' $ok ('installed {0}, earlier version {1}; no 7z to read the exe of the new installer' -f $have, $Upgrade.OldSha)
}

# What start-click.js answers to Recover, or the error it ended with.
function Get-RecoverAnswer($run) {
    try {
        return [string](Invoke-PageFunction $run 'start-click.js recover')
    } catch {
        return $_.Exception.Message
    }
}

# Presses Recover through the page, as docx-recover-text does, trying for 30 s
# while the start screen is not shown yet. False without the debugging
# channel, or when the page never took it. Recover loads the page again, so
# the connection is closed after it.
function Press-RecoverInPage($run) {
    $answer = ''
    foreach ($attempt in 1..30) {
        if (-not (Test-PageChannel)) { break }
        $answer = Get-RecoverAnswer $run
        if ($answer.StartsWith('OK')) { break }
        Start-Sleep -Seconds 1
    }
    if ($answer) { Add-Note $run ('Recover through the page: ' + $answer) }
    Close-Cdp
    return $answer.StartsWith('OK')
}

# Presses Recover on the start screen: through the page, or with the keys
# Get-ButtonKeys gives. Returns pressed or not-in-foreground.
function Press-Recover($run) {
    if (Press-RecoverInPage $run) { return 'pressed' }
    $window = Get-MainWindow $run.ProcessId
    if (-not (Set-Foreground $window)) { return 'not-in-foreground' }
    Start-Sleep -Milliseconds 500
    Click-WindowCorner $window
    Start-Sleep -Milliseconds 500
    Send-Keys (Get-ButtonKeys 'Recover')
    return 'pressed'
}

# Presses Recover, waits for the editor and saves the document under another
# name with Save As: a recovered document is not saved over its file. The
# typed word must be in the saved copy. Returns what it saw, 'recovered' when
# it was there.
function Get-RecoveredText($run) {
    $pressed = Press-Recover $run
    if ($pressed -ne 'pressed') { return $pressed }
    $ready = Wait-Until 120 { (Read-SharedText $run.Log).Contains('Document ready') }
    if (-not $ready) { return 'recovery-not-opened' }
    Add-Note $run ('log: [RECOVER] replay n=' + (Get-LogValue $run.Log $ReplayPattern))
    # The recorded changes are applied after the editor says it is ready.
    Start-Sleep -Seconds 3
    $copy = Join-Path $Upgrade.RoundOut 'recovered.docx'
    $saved = Save-AsPdf $run $copy
    if ($saved -ne 'exported') { return $saved }
    if (Test-ZipPartMatch $copy 'word/document.xml' $Typed) { return 'recovered' }
    return 'saved-without-the-typed-text'
}

# The settings file is still in the config folder of the new identifier, as
# it was written. Windows has no setting whose value a start logs.
function Test-SettingKept([string]$wantSha) {
    $path = Join-Path (Get-ConfigDirOf $Upgrade.ToId) $SettingFile
    $have = Get-Sha256 $path
    $ok = ($have -ne '') -and ($have -eq $wantSha)
    $found = 'missing'
    if ($have) { $found = 'sha256 ' + $have }
    Add-Check 'setting-kept' $ok ('{0}: {1}, written with sha256 {2}' -f $path, $found, $wantSha)
}

# The three documents the earlier version opened are all in the recent files
# of the new version. Read on its first start, before Recover or Save As adds
# an entry that could stand in for a lost one.
function Test-RecentKept($documents) {
    $store = Join-Path (Get-ConfigDirOf $Upgrade.ToId) 'recent-files.json'
    $script = Join-Path $HarnessDir 'recent_kept.py'
    # Anything Python writes to standard error must not stop the script (5.1).
    $ErrorActionPreference = 'Continue'
    $detail = & $Upgrade.Python -I $script $store $documents['recent-a'] $documents['recent-b'] $documents['killed']
    if ($env:HARNESS_MODE -eq 'release' -and $LASTEXITCODE -notin 0, 1) {
        Stop-Harness 'recent files probe failed'
    }
    $ok = ($LASTEXITCODE -eq 0)
    Add-Check 'recent-kept' $ok (@($detail) -join ' ')
}

# The new version did not start: every check of its start is recorded as
# failed, so that no round, lose-recover included, passes without it.
function Add-StartFailed {
    $reason = 'the new version did not start with no document'
    foreach ($name in 'started', 'recover-offered', 'recover-text', 'recent-kept', 'setting-kept', 'log-in-cache') {
        Add-Check $name $false $reason
    }
}

# Starts the new version with no document: recovery, the recent files, the
# setting and where the log is.
function Test-StartScreen($documents, [string]$settingSha) {
    $run = New-DocumentRun 'new-start' $documents['killed']
    if (-not (Start-RunApp $run $false)) {
        Add-StartFailed
        return
    }
    Add-Check 'started' $true ('pid ' + $run.ProcessId)
    [void](Wait-Until 60 { (Get-LogValue (Find-InstanceLog $run.ProcessId) $CandidatesPattern) -ne '' })
    $run.Log = Find-InstanceLog $run.ProcessId
    $offered = Get-LogValue $run.Log $CandidatesPattern
    $isOffered = ($offered -ne '') -and ([int]$offered -ge 1)
    $shown = 'not logged'
    if ($offered) { $shown = $offered }
    Add-Check 'recover-offered' $isOffered ('log: [RECOVER] candidates=' + $shown)
    Test-RecentKept $documents
    if ($isOffered) {
        $seen = Get-RecoveredText $run
        Add-Check 'recover-text' ($seen -eq 'recovered') ($seen + '; ' + $run.Detail)
    } else {
        Add-Check 'recover-text' $false 'nothing was offered to recover'
    }
    Test-SettingKept $settingSha
    Add-Check 'log-in-cache' (Test-InUserCache $run.Log) ('log of the new version: ' + $run.Log)
    [void](Save-Screenshot (Join-Path $Upgrade.RoundOut 'new-start.png'))
    Save-RunLog $run 'new-start.log'
    if ($env:HARNESS_F1 -eq '1' -and (Split-Path -Leaf $Upgrade.RoundOut) -ceq 'keep') {
        & $Upgrade.Python (Join-Path $HarnessDir 'font_journey.py') first $Upgrade.RoundOut $run.ProcessId | Out-Host
        $Upgrade.FontError = $LASTEXITCODE -ne 0
    }
    Dismiss-Dialogs $run.ProcessId
    Write-Log ('new version closed after the start screen: ' + (Close-App $run.ProcessId))
}

# --- result ---------------------------------------------------------------------

function Write-UpgradeResult([double]$seconds) {
    $verdict = 'ok'
    if ($Upgrade.Unexpected -gt 0) { $verdict = 'failed' }
    $date = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz', [System.Globalization.CultureInfo]::InvariantCulture)
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add('{')
    $lines.Add('  "date": ' + (ConvertTo-JsonString $date) + ',')
    $lines.Add('  "from": ' + (ConvertTo-JsonString (Split-Path -Leaf $Upgrade.From)) + ',')
    $lines.Add('  "from_binary_sha256": ' + (ConvertTo-JsonString $Upgrade.OldSha) + ',')
    $lines.Add('  "to": ' + (ConvertTo-JsonString (Split-Path -Leaf $Upgrade.To)) + ',')
    $lines.Add('  "to_binary_sha256": ' + (ConvertTo-JsonString (Get-InstalledSha256)) + ',')
    $lines.Add('  "from_id": ' + (ConvertTo-JsonString $Upgrade.FromId) + ',')
    $lines.Add('  "to_id": ' + (ConvertTo-JsonString $Upgrade.ToId) + ',')
    $lines.Add('  "lost": ' + (ConvertTo-JsonString $Upgrade.Lose) + ',')
    $lines.Add('  "verdict": ' + (ConvertTo-JsonString $verdict) + ',')
    $lines.Add('  "seconds": ' + [Math]::Floor($seconds) + ',')
    $lines.Add('  "checks": [')
    $last = $Upgrade.Checks.Count - 1
    for ($index = 0; $index -le $last; $index++) {
        $comma = ','
        if ($index -eq $last) { $comma = '' }
        $lines.Add('    ' + $Upgrade.Checks[$index] + $comma)
    }
    $lines.Add('  ]')
    $lines.Add('}')
    $newline = [string][char]10
    $file = Join-Path $Upgrade.RoundOut 'upgrade.json'
    [System.IO.File]::WriteAllText($file, (($lines.ToArray() -join $newline) + $newline), (New-Object System.Text.UTF8Encoding($false)))
    [Console]::Out.WriteLine($file)
}

# One round: the earlier version, the state, the new version over it and the
# checks, in the folder of the round.
function Invoke-Round($options, [string]$round) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    $Upgrade.Lose = ''
    if ($round -ne 'keep') { $Upgrade.Lose = $round.Substring('lose-'.Length) }
    $Upgrade.RoundOut = Join-Path $Upgrade.Out $round
    $Upgrade.Checks = New-Object System.Collections.ArrayList
    $Upgrade.Unexpected = 0
    Write-Log ('round ' + $round)
    New-Item -ItemType Directory -Force -Path $Upgrade.RoundOut | Out-Null
    Test-StateFree
    $documents = New-Documents $options

    Install-App $Upgrade.From 'previous'
    $Upgrade.Exe = Get-AppExe
    $Upgrade.OldSha = Get-InstalledSha256
    $checkFonts = $env:HARNESS_F1 -eq '1' -and $round -ceq 'keep'
    if ($checkFonts) {
        if ($env:HARNESS_JOURNEYS -ne '1') { Stop-Harness 'F1 requires journeys' }
        & $Upgrade.Python (Join-Path $HarnessDir 'font_journey.py') previous $Upgrade.RoundOut | Out-Host
        if ($LASTEXITCODE -ne 0) { Stop-Harness 'incomplete F1 preparation' }
    }
    Set-SeededSetting
    $settingSha = Get-Sha256 (Join-Path (Get-ConfigDirOf $Upgrade.FromId) $SettingFile)
    Add-RecentFile $documents['recent-a']
    Add-RecentFile $documents['recent-b']
    Add-KilledDocument $documents['killed']
    Remove-LostState $documents

    Install-App $Upgrade.To
    $Upgrade.Exe = Get-AppExe
    Test-BinaryIsNew
    $Upgrade.FontError = $false
    Test-StartScreen $documents $settingSha
    Write-UpgradeResult $watch.Elapsed.TotalSeconds
    if ($Upgrade.FontError) { Stop-Harness 'first upgraded font generation not verified' }
    if ($Upgrade.Unexpected -gt 0) { $Upgrade.FailedRounds += $round }
    if ($env:HARNESS_JOURNEYS -eq '1' -and $round -ceq 'keep') {
        if ($Upgrade.Unexpected -or @(Get-AppProcessIds).Count) { Stop-Harness 'journeys require a clean keep' }
        if ($checkFonts) {
            & $Upgrade.Python (Join-Path $HarnessDir 'font_journey.py') target $Upgrade.RoundOut | Out-Host
            if ($LASTEXITCODE -ne 0) { Stop-Harness 'incomplete F1 export' }
        }
        & $Upgrade.Python (Join-Path $HarnessDir 'journey_windows.py') $Upgrade.RoundOut $Upgrade.From $Upgrade.To | Out-Host
        if ($LASTEXITCODE -ne 0) { Stop-Harness 'incomplete Windows journeys' }
    }
}

# Runs the rounds and returns the exit status.
function Invoke-Upgrade {
    if (-not (Test-Windows)) { Stop-Harness 'upgrade.ps1 drives the Windows app: run it on Windows' }
    Confirm-Arguments
    if ($env:HARNESS_JOURNEYS -eq '1') {
        if (-not $Upgrade.From -or $Upgrade.FromId -cne 'org.euro-office.lite' -or
            $Upgrade.ToId -cne $Upgrade.FromId -or $Upgrade.Rounds -cnotcontains 'keep' -or
            @($Upgrade.Rounds | Where-Object { $_ -eq 'keep' }).Count -ne 1) {
            Stop-Harness 'journeys require explicit NSIS installers and one keep round'
        }
    }
    New-Item -ItemType Directory -Force -Path $Upgrade.Out | Out-Null
    Resolve-From
    $options = New-Options 'upgrade' '' '' $false $false $Upgrade.Out $Upgrade.ClearDesktop
    $options.Python = Find-Python
    if (-not $options.Python) { Stop-Harness 'no Python to make the documents' }
    $Upgrade.Python = $options.Python
    if ($env:HARNESS_JOURNEYS -eq '1') {
        & $Upgrade.Python (Join-Path $HarnessDir 'journey_windows.py') --preflight $Upgrade.From $Upgrade.To | Out-Host
        if ($LASTEXITCODE -ne 0) { Stop-Harness 'Windows journey preflight failed' }
    }
    Initialize-Native
    Enable-CdpForApps
    if ($Upgrade.ClearDesktop) {
        $script:ClearsDesktop = $true
        try {
            Clear-Desktop
        } catch {
            Write-Log ('the desktop could not be cleared: ' + $_.Exception.Message)
        }
    }
    foreach ($round in $Upgrade.Rounds) {
        Invoke-Round $options $round | Out-Null
    }
    if ($Upgrade.FailedRounds.Count -eq 0) { return 0 }
    Write-Log ('rounds that did not go as expected: ' + ($Upgrade.FailedRounds -join ' '))
    return 1
}

# Dot-sourced (selftest.ps1): only the functions are wanted.
if ($MyInvocation.InvocationName -eq '.') { return }

exit (Invoke-Upgrade)
