# selftest.ps1 [-Inputs DIR]: checks the parts of the Windows harness that need
# no window, on any system with PowerShell: the case files, the key table, the
# byte and zip checks, and a whole run of every case against a stand-in for the
# app that writes the log lines and files a fixed build would.
# It does not start the app, send a key or open a window.
# Exit status: 0 every check passed, 1 some check failed.
param(
    [string]$Inputs
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
# run.ps1 has a parameter of the same name, and dot-sourcing it resets it.
$GivenInputs = $Inputs
. (Join-Path $PSScriptRoot 'run.ps1')

$Failures = New-Object System.Collections.ArrayList
$Work = Join-Path ([System.IO.Path]::GetTempPath()) ('eol-harness-selftest-' + [System.Diagnostics.Process]::GetCurrentProcess().Id)

function Assert-Equal([string]$what, $actual, $expected) {
    if ([string]$actual -ceq [string]$expected) {
        Write-Output ('ok   ' + $what)
        return
    }
    [void]$Failures.Add($what)
    Write-Output ('FAIL ' + $what + ': got <' + $actual + '>, wanted <' + $expected + '>')
}

function Format-Codes($codes) {
    return (@($codes | ForEach-Object { '{0:X2}' -f $_ }) -join ' ')
}

function Write-Bytes([string]$name, [byte[]]$bytes) {
    $path = Join-Path $Work $name
    [System.IO.File]::WriteAllBytes($path, $bytes)
    return $path
}

function New-Zip([string]$path, $parts) {
    if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force }
    $zip = [System.IO.Compression.ZipFile]::Open($path, [System.IO.Compression.ZipArchiveMode]::Create)
    foreach ($name in $parts.Keys) {
        $writer = New-Object System.IO.StreamWriter($zip.CreateEntry($name).Open())
        $writer.Write($parts[$name])
        $writer.Dispose()
    }
    $zip.Dispose()
}

# A one-page PDF with a line of Helvetica text per entry of LINES.
function New-Pdf([string]$path, [string[]]$lines) {
    $newline = [string][char]10
    $shown = @($lines | ForEach-Object { '(' + $_ + ') Tj T*' }) -join ' '
    $content = 'BT /F1 12 Tf 72 720 Td 14 TL ' + $shown + ' ET'
    $objects = @(
        '<< /Type /Catalog /Pages 2 0 R >>',
        '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
        '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>',
        ('<< /Length ' + $content.Length + ' >>' + $newline + 'stream' + $newline + $content + $newline + 'endstream'),
        '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>'
    )
    $body = '%PDF-1.4' + $newline
    $table = 'xref' + $newline + '0 6' + $newline + '0000000000 65535 f ' + $newline
    for ($index = 0; $index -lt $objects.Count; $index++) {
        $table += $body.Length.ToString('0000000000') + ' 00000 n ' + $newline
        $body += ($index + 1).ToString() + ' 0 obj' + $newline + $objects[$index] + $newline + 'endobj' + $newline
    }
    $trailer = 'trailer' + $newline + '<< /Size 6 /Root 1 0 R >>' + $newline + 'startxref' + $newline + $body.Length + $newline + '%%EOF' + $newline
    [System.IO.File]::WriteAllText($path, $body + $table + $trailer, [System.Text.Encoding]::ASCII)
}

# --- checks without the app ----------------------------------------------------

function Test-Scripts {
    foreach ($script in (Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.ps1')) {
        $tokens = $null
        $errors = $null
        [void][System.Management.Automation.Language.Parser]::ParseFile($script.FullName, [ref]$tokens, [ref]$errors)
        Assert-Equal ('parses: ' + $script.Name) @($errors).Count 0
        $text = [System.IO.File]::ReadAllText($script.FullName)
        Assert-Equal ('ASCII only: ' + $script.Name) ([regex]::IsMatch($text, '[^\x00-\x7F]')) $false
    }
    Initialize-Native
    Assert-Equal 'the user32 declarations compile' ($null -ne ('EolNative' -as [type])) $true
}

function Test-ProcessImage {
    if ($env:OS -ne 'Windows_NT') { return }
    $mode = $env:HARNESS_MODE
    $current = [System.Diagnostics.Process]::GetCurrentProcess()
    try {
        $env:HARNESS_MODE = 'release'
        $exe = $current.MainModule.FileName
        $wrong = Join-Path $env:SystemRoot 'System32\ntdll.dll'
        $started = [pscustomobject]@{ Id = $current.Id; Handle = $current.Handle; HasExited = $false; Path = '' }
        Test-RunningBinary $started $exe
        $started.Path = $wrong
        Test-RunningBinary $started $exe
        $message = ''
        try { Test-RunningBinary $started $wrong } catch { $message = $_.Exception.Message }
        Assert-Equal 'reject a different process image' $message 'stopped: unexpected process executable'
        $started.HasExited = $true
        $message = ''
        try { Test-RunningBinary $started $exe } catch { $message = $_.Exception.Message }
        Assert-Equal 'reject an exited process' $message 'stopped: process exited before executable verification'
    } finally {
        $current.Dispose()
        $env:HARNESS_MODE = $mode
    }
}

# What the case files say, read without run.ps1: the cases that run on Windows
# are those without a platforms line or with windows in it, and none that needs
# an earlier version next to the installed one.
function Get-ExpectedCaseCounts {
    $names = @()
    $skipped = @()
    $files = @(Get-ChildItem -LiteralPath (Join-Path $HarnessDir 'cases') -Filter '*.toml')
    foreach ($file in $files) {
        $names += $file.BaseName
        $text = [System.IO.File]::ReadAllText($file.FullName)
        $platforms = [regex]::Match($text, '(?m)^platforms\s*=\s*["'']([^"'']*)["'']')
        $notWindows = $platforms.Success -and -not ($platforms.Groups[1].Value -split '\s+' -ccontains 'windows')
        $needsPrevious = [regex]::IsMatch($text, '(?m)^(first|second)_app\s*=\s*["'']previous["'']')
        if ($notWindows -or $needsPrevious) { $skipped += $file.BaseName }
    }
    [Array]::Sort($skipped, [StringComparer]::Ordinal)
    return @{ Count = $names.Count; Skipped = $skipped }
}

function Test-CaseFiles {
    $names = @(Get-SelectedCases 'all')
    Assert-Equal 'number of cases' $names.Count (Get-ExpectedCaseCounts).Count
    foreach ($name in $names) {
        $case = Read-CaseFile (Join-Path (Join-Path $HarnessDir 'cases') ($name + '.toml'))
        # A new-save case starts from no file, so it has no input.
        $startsFromNothing = ($null -ne $case) -and ((Get-CaseValue $case 'action') -eq 'new-save')
        $hasInput = ($null -ne $case) -and (Get-CaseValue $case 'input') -and (Get-CaseValue $case 'generate')
        $complete = ($null -ne $case) -and ($hasInput -or $startsFromNothing) -and (Get-CaseValue $case 'expect')
        Assert-Equal ('case reads: ' + $name) ([bool]$complete) $true
        Assert-Equal ('case keys have codes: ' + $name) (Test-CaseKeys $case) $true
    }
    $xlsx = Read-CaseFile (Join-Path (Join-Path $HarnessDir 'cases') 'xlsx-save-zip.toml')
    $matches4 = @(Get-CaseMatches $xlsx)
    Assert-Equal 'xlsx-save-zip has four matches' $matches4.Count 4
    Assert-Equal 'matches come in order' $matches4[3] 'xl/sharedStrings.xml Harness75'
    Assert-Equal 'a single-quoted value is literal' (Get-CaseValue $xlsx 'match_1') 'xl/worksheets/sheet1.xml <c r="A1"[^>]*>[[:space:]]*<v>1234.5</v>'
    $emoji = Read-CaseFile (Join-Path (Join-Path $HarnessDir 'cases') 'txt-emoji.toml')
    Assert-Equal 'expect' (Get-ExpectedOutcome $emoji $false) 'rejected-with-dialog'
    Assert-Equal 'control_expect with -Control' (Get-ExpectedOutcome $emoji $true) 'opens-empty'
    Assert-Equal 'expect when the case has no control_expect' (Get-ExpectedOutcome $xlsx $true) 'saved-as-expected'
    Assert-Equal 'a case without platforms runs on Windows' (Get-PlatformSkipReason @{}) ''
    Assert-Equal 'a case for windows and macos runs on Windows' (Get-PlatformSkipReason $xlsx) ''
    Assert-Equal 'a case for linux is skipped on Windows' (Get-PlatformSkipReason @{ platforms = 'linux' }) 'the case is for linux'
    Assert-Equal 'a case for linux and windows runs on Windows' (Get-PlatformSkipReason @{ platforms = 'linux windows' }) ''
    $options = New-Options 'all' '' '' $true $false (Join-Path $Work 'options')
    Add-SkippedResult $options 'only-linux' @{ expect = 'state-as-expected'; control_expect = 'state-mismatch'; platforms = 'linux' } 'the case is for linux'
    $skipped = $options.Results[0] | ConvertFrom-Json
    Assert-Equal 'skipped: ok, observed and the flag' ('{0} {1} {2}' -f $skipped.ok, $skipped.observed, $skipped.skipped) 'True skipped True'
    Assert-Equal 'skipped: expected follows -Control' $skipped.expected 'state-mismatch'
    Assert-Equal 'skipped: the detail says why' $skipped.detail 'skipped on Windows: the case is for linux'
    $bad = Join-Path $Work 'bad.toml'
    [System.IO.File]::WriteAllText($bad, 'input = unquoted')
    Assert-Equal 'a line outside the format is refused' ($null -eq (Read-CaseFile $bad)) $true
}

function Test-Keys {
    Assert-Equal 'ctrl+End' (Format-Codes (ConvertTo-KeyChord 'ctrl+End')) '11 23'
    Assert-Equal 'ctrl+Home' (Format-Codes (ConvertTo-KeyChord 'ctrl+Home')) '11 24'
    Assert-Equal 'ctrl+s' (Format-Codes (ConvertTo-KeyChord 'ctrl+s')) '11 53'
    Assert-Equal 'F2' (Format-Codes (ConvertTo-KeyChord 'F2')) '71'
    Assert-Equal 'F12' (Format-Codes (ConvertTo-KeyChord 'F12')) '7B'
    Assert-Equal 'End' (Format-Codes (ConvertTo-KeyChord 'End')) '23'
    Assert-Equal 'Down' (Format-Codes (ConvertTo-KeyChord 'Down')) '28'
    Assert-Equal 'Return' (Format-Codes (ConvertTo-KeyChord 'Return')) '0D'
    Assert-Equal 'ctrl+shift+7' (Format-Codes (ConvertTo-KeyChord 'ctrl+shift+7')) '11 10 37'
    $chords = ConvertTo-KeyChords 'ctrl+End F2 End'
    Assert-Equal 'a key list is one chord per word' $chords.Count 3
    Assert-Equal 'first chord of the list' (Format-Codes $chords[0]) '11 23'
    Assert-Equal 'an empty key list has no chords' (ConvertTo-KeyChords '').Count 0
    $refused = $false
    try { [void](ConvertTo-KeyChord 'ctrl+end') } catch { $refused = $true }
    Assert-Equal 'an unknown key name is refused' $refused $true
}

function Test-ByteChecks {
    $whole = Write-Bytes 'a.txt' ([byte[]](0x61, 0x0D, 0x0A, 0x62))
    $same = Write-Bytes 'b.txt' ([byte[]](0x61, 0x0D, 0x0A, 0x62))
    $other = Write-Bytes 'c.txt' ([byte[]](0x61, 0x0D, 0x0A, 0x63))
    $short = Write-Bytes 'd.txt' ([byte[]](0x61, 0x0D))
    $bomOnly = Write-Bytes 'e.txt' ([byte[]](0xEF, 0xBB, 0xBF, 0x0A))
    $utf16Break = Write-Bytes 'f.txt' ([byte[]](0xFF, 0xFE, 0x0D, 0x00, 0x0A, 0x00))
    Assert-Equal 'sha256 of a known file' (Get-Sha256 (Write-Bytes 'abc.txt' ([byte[]](0x61, 0x62, 0x63)))) 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'
    Assert-Equal 'sha256 of a missing file is empty' (Get-Sha256 (Join-Path $Work 'none')) ''
    Assert-Equal 'equal files' (Test-SameBytes $whole $same) $true
    Assert-Equal 'different files' (Test-SameBytes $whole $other) $false
    Assert-Equal 'first different byte' (Get-FirstDifference $other $whole) 'byte 4: saved 0x63, expected 0x62'
    Assert-Equal 'a shorter file' (Get-FirstDifference $short $whole) 'byte 3: one file ends before it'
    Assert-Equal 'payload of text' (Get-TextPayloadCount $whole) 2
    Assert-Equal 'payload of a BOM and a line break' (Get-TextPayloadCount $bomOnly) 0
    Assert-Equal 'payload of a UTF-16 line break' (Get-TextPayloadCount $utf16Break) 0
}

function Test-ZipChecks([string]$inputs) {
    $docx = Join-Path (Join-Path $inputs 'docx-edit-save') 'edit.docx'
    $xlsx = Join-Path (Join-Path $inputs 'xlsx-save-zip') 'cells.xlsx'
    Assert-Equal 'docx part has a paragraph' (Test-ZipPartMatch $docx 'word/document.xml' 'Paragraph 2: the quick brown fox') $true
    Assert-Equal 'docx part lacks the typed word' (Test-ZipPartMatch $docx 'word/document.xml' 'Harness75edit') $false
    Assert-Equal 'a missing part does not match' (Test-ZipPartMatch $docx 'word/none.xml' 'Paragraph') $false
    Assert-Equal 'a file that is no zip does not match' (Test-ZipPartMatch (Write-Bytes 'no.zip' ([byte[]](1, 2, 3))) 'a' 'a') $false
    Assert-Equal 'POSIX class in a pattern' (Test-ZipPartMatch $xlsx 'xl/worksheets/sheet1.xml' '<c r="B1"[^>]*>[[:space:]]*<v>1234.5</v>') $true
    Assert-Equal 'a pattern that is not there' (Test-ZipPartMatch $xlsx 'xl/worksheets/sheet1.xml' '<c r="A2"') $false
    Assert-Equal 'a pattern matches within one line, like grep' (Test-ZipPartMatch $xlsx 'xl/worksheets/sheet1.xml' '<sheetData>[[:space:]]*<row') $false
}

function Test-PdfChecks {
    $pdf = Join-Path $Work 'text.pdf'
    New-Pdf $pdf @('Paragraph 0: the quick brown fox', '1,234.50')
    $zip = Write-Bytes 'zip.pdf' ([byte[]](0x50, 0x4B, 3, 4, 0, 0))
    Assert-Equal 'a PDF starts with %PDF-' (Test-PdfHeader $pdf) $true
    Assert-Equal 'a zip is not a PDF' (Test-PdfHeader $zip) $false
    Assert-Equal 'a file of two bytes is not a PDF' (Test-PdfHeader (Write-Bytes 'short.pdf' ([byte[]](0x25, 0x50)))) $false
    Assert-Equal 'the export goes next to the document' (Get-ExportFile (Join-Path $Work 'a.docx')) (Join-Path $Work 'exported.pdf')
    Assert-Equal 'a line matches' (Test-LineMatch @('1234.5', '1.234,50') '1[^0-9]{0,3}234[.,]50') $true
    Assert-Equal 'no line matches' (Test-LineMatch @('1234.5') '1[^0-9]{0,3}234[.,]50') $false
    $run = New-Run 'pdf'
    Check-PdfText $run $zip
    Assert-Equal 'pdf-text: not a PDF' $run.Observed 'exported-not-pdf'
    Test-PdfWithoutTool $pdf
    $tool = Find-PdfToText
    if (-not $tool) {
        Write-Output 'skip pdf-text with pdftotext: this machine has none'
        return
    }
    Assert-Equal 'pdftotext -v says a version' ((Get-PdfToTextVersion $tool) -match 'version') $true
    $run = New-Run 'pdf'
    $run.Case = @{ match_1 = 'Paragraph 0: the quick'; match_2 = '1[^0-9]{0,3}234[.,]50' }
    Check-PdfText $run $pdf
    Assert-Equal 'pdf-text: every match is there' $run.Observed 'exported-as-expected'
    $run = New-Run 'pdf'
    $run.Case = @{ match_1 = 'Paragraph 9' }
    Check-PdfText $run $pdf
    Assert-Equal 'pdf-text: a match is missing' $run.Observed 'exported-missing-content'
}

# A machine without pdftotext: the case fails instead of passing on the header.
# The stand-in lives in this function's scope and goes when it returns.
function Test-PdfWithoutTool([string]$pdf) {
    function Find-PdfToText { return '' }
    $run = New-Run 'pdf'
    $run.Case = @{ match_1 = 'Paragraph 0: the quick' }
    Check-PdfText $run $pdf
    Assert-Equal 'pdf-text without pdftotext' $run.Observed 'no-pdftotext'
}

# The ways an open that failed shows, and those of an open that worked.
function Test-OpenSignals {
    $Fake.Alive = $true
    $log = Join-Path $Work 'signals.log'
    $run = New-Run 'signals'
    $run.Log = $log
    [System.IO.File]::WriteAllText($log, '[STARTUP] begin')
    Assert-Equal 'no signal yet' (Get-OpenState $run) ''
    [System.IO.File]::WriteAllText($log, '[EO] Document ready: docType=cell')
    Assert-Equal 'Document ready' (Get-OpenState $run) 'ready'
    [System.IO.File]::WriteAllText($log, 'load failed errorCode=-82 errorDescription=x')
    Assert-Equal 'errorCode= from the editor' (Get-OpenState $run) 'failed'
    [System.IO.File]::WriteAllText($log, '[OPEN] failed file=a.txt error=x')
    Assert-Equal '[OPEN] failed' (Get-OpenState $run) 'failed'
    [System.IO.File]::WriteAllText($log, '[OPEN] markdown success bytes=68')
    Assert-Equal '[OPEN] markdown success' (Get-OpenState $run) 'ready'
    [System.IO.File]::WriteAllText($log, '[OPEN] markdown failed: not a Markdown file')
    Assert-Equal '[OPEN] markdown failed' (Get-OpenState $run) 'failed'
    [System.IO.File]::WriteAllText($log, '[STARTUP] begin')
    $Fake.Dialogs = @(New-Object PSObject -Property @{ Handle = [IntPtr]2; Title = 'Error' })
    Assert-Equal 'a native dialog' (Get-OpenState $run) 'failed'
    Assert-Equal 'a line of the log' (Get-LogLine $log 'STARTUP') '[STARTUP] begin'
    $Fake.Dialogs = @()
    $Fake.Alive = $false
}

function Test-RecoverySignals {
    $log = Join-Path $Work 'recovery.log'
    [System.IO.File]::WriteAllLines($log, [string[]]@('[OPEN] success', '[RECOVER] begin session=1700000000000-42 bytes=10', '[RECOVER] candidates=2'))
    Assert-Equal 'the session a log names' (Get-LogValue $log $SessionPattern) '1700000000000-42'
    Assert-Equal 'the candidates a log names' (Get-LogValue $log $CandidatesPattern) '2'
    Assert-Equal 'a log without the line' (Get-LogValue $log '\[RECOVER\] load session=(\S+)') ''
    Assert-Equal 'a log that is not there' (Get-LogValue (Join-Path $Work 'none.log') $SessionPattern) ''
    $changes = Join-Path (Join-Path (Join-Path (Join-Path (Get-ConfigDir) 'recover') '1-2') 'changes') 'changes0.json'
    Assert-Equal 'the changes file of a session' (Get-RecoveryChanges '1-2') $changes
}

function Test-Json {
    $text = 'a"b\c' + [char]10 + [char]9 + [char]1 + 'd'
    Assert-Equal 'JSON string escapes' (ConvertTo-JsonString $text) '"a\"b\\c\n\td"'
}

# The parts of -ClearDesktop that need no window: which rectangle covers the
# screen, and which process shows a screen of a first sign-in.
function Test-FirstRunScreens {
    Assert-Equal 'a window as large as the screen covers it' (Test-RectCoversScreen @(0, 0, 1024, 768) 1024 768) $true
    Assert-Equal 'a window larger than the screen covers it' (Test-RectCoversScreen @(-8, -8, 1040, 784) 1024 768) $true
    Assert-Equal 'a smaller window does not cover the screen' (Test-RectCoversScreen @(100, 100, 800, 600) 1024 768) $false
    Assert-Equal 'a window that starts inside the screen does not cover it' (Test-RectCoversScreen @(1, 0, 1024, 768) 1024 768) $false
    Assert-Equal 'a screen without a size is not covered' (Test-RectCoversScreen @(0, 0, 1024, 768) 0 0) $false
    $windows = 'C:\Windows'
    Assert-Equal 'first sign-in: a host by its name' (Test-FirstRunProcess 'WWAHost' '' $false $windows) $true
    Assert-Equal 'first sign-in: a program of SystemApps with the foreground' (Test-FirstRunProcess 'Other' 'C:\Windows\SystemApps\Some.App_x\Other.exe' $true $windows) $true
    Assert-Equal 'first sign-in: the folder matches without case' (Test-FirstRunProcess 'Other' 'c:\windows\system32\oobe\Other.exe' $true $windows) $true
    Assert-Equal 'first sign-in: a program of SystemApps without the foreground' (Test-FirstRunProcess 'Other' 'C:\Windows\SystemApps\Some.App_x\Other.exe' $false $windows) $false
    Assert-Equal 'first sign-in: not the shell' (Test-FirstRunProcess 'explorer' 'C:\Windows\explorer.exe' $true $windows) $false
    Assert-Equal 'first sign-in: not the app' (Test-FirstRunProcess 'euro-office-lite' 'C:\Users\u\AppData\Local\Euro-Office-Lite\euro-office-lite.exe' $true $windows) $false
    Assert-Equal 'first sign-in: not a process whose path cannot be read' (Test-FirstRunProcess 'Other' '' $true $windows) $false
    $plain = New-Options 'all' '' '' $false $false (Join-Path $Work 'options')
    $clearing = New-Options 'all' '' '' $false $false (Join-Path $Work 'options') $true
    Assert-Equal 'the desktop is left alone unless -ClearDesktop is given' $plain.ClearDesktop $false
    Assert-Equal '-ClearDesktop reaches the options' $clearing.ClearDesktop $true
}

# What Close-ShellPanels does to a panel that Escape closes after
# $closesAfter of them, or never when that is 0: 'escapes=N ended=N'.
function Get-ShellPanelClosing([bool]$open, [int]$closesAfter) {
    $fakePanel = @{ Open = $open; ClosesAfter = $closesAfter; Escapes = 0; Ended = 0 }
    function Get-ForegroundShellPanel {
        if (-not $fakePanel.Open) { return $null }
        return (New-Object PSObject -Property @{ ProcessId = 70001; Description = 'a stand-in for the Start menu' })
    }
    function Get-ForegroundDescription { return 'a stand-in for the desktop' }
    function Send-Keys([string]$keys) {
        if ($keys -cne 'Escape') { throw ('the panel got ' + $keys) }
        $fakePanel.Escapes++
        if ($fakePanel.Escapes -eq $fakePanel.ClosesAfter) { $fakePanel.Open = $false }
    }
    function Stop-Process {
        $fakePanel.Ended++
        $fakePanel.Open = $false
    }
    Close-ShellPanels
    return ('escapes={0} ended={1}' -f $fakePanel.Escapes, $fakePanel.Ended)
}

# The parts of -ClearDesktop that close the Start menu or the Search panel:
# which process is one, and what is done to it on each attempt.
function Test-ShellPanels {
    Assert-Equal 'shell panel: the search box of the Start menu' (Test-ShellPanelProcess 'SearchHost') $true
    Assert-Equal 'shell panel: the Start menu' (Test-ShellPanelProcess 'StartMenuExperienceHost') $true
    Assert-Equal 'shell panel: not the shell' (Test-ShellPanelProcess 'explorer') $false
    Assert-Equal 'shell panel: not the app' (Test-ShellPanelProcess 'euro-office-lite') $false
    Assert-Equal 'shell panel: Escape first' (Get-ShellPanelStep 1) 'escape'
    Assert-Equal 'shell panel: Escape on the last attempt with it' (Get-ShellPanelStep $ShellPanelEscapes) 'escape'
    Assert-Equal 'shell panel: then its process is ended' (Get-ShellPanelStep ($ShellPanelEscapes + 1)) 'end'
    Assert-Equal 'shell panel: nothing is sent when it does not have the foreground' (Get-ShellPanelClosing $false 0) 'escapes=0 ended=0'
    Assert-Equal 'shell panel: one Escape when that closes it' (Get-ShellPanelClosing $true 1) 'escapes=1 ended=0'
    Assert-Equal 'shell panel: a second Escape when the first did not' (Get-ShellPanelClosing $true 2) 'escapes=2 ended=0'
    Assert-Equal 'shell panel: its process is ended once when Escape does not close it' (Get-ShellPanelClosing $true 0) ('escapes={0} ended=1' -f $ShellPanelEscapes)
    Assert-Equal 'the Start menu is left alone unless -ClearDesktop is given' $ClearsDesktop $false
}

# The log of a pid that an earlier process had: only a log that began after
# the harness started the app is its own.
function Test-InstanceLogs {
    $root = Get-TempRoot
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    $old = Join-Path $root 'js-debug-1700000001000-777.log'
    $own = Join-Path $root 'js-debug-1700000060000-777.log'
    [System.IO.File]::WriteAllText($old, '[EO] Document ready')
    Assert-Equal 'log: without a recorded start, the newest of the pid' (Find-InstanceLog 777) $old
    $LaunchedAt[777] = [long]1700000050000
    Assert-Equal 'log: one of an earlier process with the pid is left out' (Find-InstanceLog 777) ''
    [System.IO.File]::WriteAllText($own, '[STARTUP] begin')
    Assert-Equal 'log: the one that began after the start' (Find-InstanceLog 777) $own
    $LaunchedAt[777] = [long]1700000060500
    Assert-Equal 'log: a second of margin for the clocks' (Find-InstanceLog 777) $own
    Assert-Equal 'log: the start of a log name' (Get-LogStartMs 'js-debug-1700000060000-777.log') 1700000060000
    $LaunchedAt.Remove(777)
    Remove-Item -LiteralPath $old, $own -Force
}

# The keys of the Input domain for the key names of the case files, and the
# events of a chord, with the commands to the page recorded instead of sent.
function Test-CdpKeys {
    $sentEvents = New-Object System.Collections.ArrayList
    function Invoke-Cdp([string]$method, $params) {
        $text = $method
        if ($params.ContainsKey('type')) {
            $text = $params['type'] + ' ' + $params['key'] + ' ' + $params['modifiers']
            if ($params.ContainsKey('text')) { $text += ' text=' + $params['text'] }
        }
        [void]$sentEvents.Add($text)
        return $null
    }
    Assert-Equal 'cdp key: End' ((Get-CdpKey 'End') -join ' ') 'End End 35'
    Assert-Equal 'cdp key: Return' ((Get-CdpKey 'Return') -join ' ') 'Enter Enter 13'
    Assert-Equal 'cdp key: a letter' ((Get-CdpKey 's') -join ' ') 's KeyS 83'
    Assert-Equal 'cdp key: a digit' ((Get-CdpKey '7') -join ' ') '7 Digit7 55'
    $refused = $false
    try { [void](Get-CdpKey 'NoSuchKey') } catch { $refused = $true }
    Assert-Equal 'cdp key: an unknown name is refused' $refused $true
    Assert-Equal 'cdp chord: ctrl+s, keydown events' (Send-CdpChord 'ctrl+s') 2
    Assert-Equal 'cdp chord: ctrl+s, events' ($sentEvents -join ', ') 'rawKeyDown Control 2, rawKeyDown s 2, keyUp s 2, keyUp Control 0'
    $sentEvents.Clear()
    [void](Send-CdpChord 'shift')
    Assert-Equal 'cdp chord: a lone shift' ($sentEvents -join ', ') 'rawKeyDown Shift 0, keyUp Shift 0'
    $sentEvents.Clear()
    [void](Send-CdpChord 'shift+z')
    Assert-Equal 'cdp chord: shift and a letter write it' ($sentEvents -join ', ') 'rawKeyDown Shift 8, keyDown z 8 text=Z, keyUp z 8, keyUp Shift 0'
    $sentEvents.Clear()
    [void](Send-CdpCharacter 'Z')
    [void](Send-CdpCharacter ([char]0x0409))
    Assert-Equal 'cdp text: a letter and a character of another script' ($sentEvents -join ', ') 'keyDown Z 0 text=Z, keyUp Z 0, Input.insertText'
    Assert-Equal 'cdp: the port and its argument' (Get-CdpBrowserArguments) '--remote-debugging-port=9222'
    Assert-Equal 'page input: keys unless told' (Get-PageInput) 'keys'
    $env:HARNESS_PAGE_INPUT = 'cdp'
    Assert-Equal 'page input: keys without the channel' (Get-PageInput) 'keys'
    $Cdp.Enabled = $true
    Assert-Equal 'page input: cdp with the channel' (Get-PageInput) 'cdp'
    $Cdp.Broken = $true
    Assert-Equal 'page input: keys once the channel is broken' (Get-PageInput) 'keys'
    $Cdp.Enabled = $false
    $Cdp.Broken = $false
    Remove-Item -Path Env:HARNESS_PAGE_INPUT
    $run = New-Run 'watch'
    $run.KeysSent = 3
    Stop-InputWatch $run 'edit'
    Assert-Equal 'input watch: the way is said without the channel' $run.Detail 'input edit (keys): sent keys=3, page not asked'
}

# The JavaScript of a probe, and how a case is judged by what it answers.
function Test-ProbeParts {
    $expression = Get-ProbeExpression 'sheet-cells.js A1 B1'
    Assert-Equal 'probe: the arguments of the call' $expression.Contains('    )(["A1", "B1"], editor, win, need);') $true
    Assert-Equal 'probe: the function of the file' $expression.Contains('sheet-cells.js') $true
    Assert-Equal 'probe: a file that is not there' (Get-ProbeExpression 'none.js') ''
    $fakeAnswer = @{ Text = '' }
    function Invoke-PageFunction($run, [string]$spec) { return $fakeAnswer.Text }
    $run = New-Run 'probe'
    $run.Dir = $Work
    $run.Case = @{ probe = 'word-text.js'; probe_seconds = '0'; match_1 = '^text=a$'; match_2 = '^pages=1$' }
    $fakeAnswer.Text = 'pages=1' + [char]10 + 'text=a'
    Invoke-CaseProbe $run
    Assert-Equal 'probe: every match' $run.Observed 'state-as-expected'
    Assert-Equal 'probe: the state is kept' ([System.IO.File]::ReadAllText((Join-Path $Work 'state.txt'))) ('pages=1' + [char]10 + 'text=a' + [char]10)
    $run = New-Run 'probe'
    $run.Dir = $Work
    $run.Case = @{ probe = 'word-text.js'; probe_seconds = '0'; match_1 = '^text=b$' }
    Invoke-CaseProbe $run
    Assert-Equal 'probe: a match missing' ($run.Observed + ' ' + $run.Detail.Contains('not found: ^text=b$')) 'state-mismatch True'
    $fakeAnswer.Text = 'PROBE-ERROR no Asc.editor in the page'
    $run.Detail = ''
    Invoke-CaseProbe $run
    Assert-Equal 'probe: an error of the page' ($run.Observed + ' ' + $run.Detail) 'probe-failed probe: PROBE-ERROR no Asc.editor in the page'
    $run = New-Run 'probe'
    $run.Case = @{ probe = 'word-text.js' }
    Invoke-CaseProbe $run
    Assert-Equal 'probe: a case without match_N' $run.Observed 'bad-case-file'
    $fakeAnswer.Text = 'no asc_setBorderSide in the editor'
    $run = New-Run 'do'
    $run.Case = @{ do = 'sheet-style-border.js Totals left Medium 00B050' }
    Assert-Equal 'do: an answer that is not OK' ((Invoke-CaseDo $run 'do').ToString() + ' ' + $run.Observed) 'False do-failed'
    $fakeAnswer.Text = 'OK updated'
    $run = New-Run 'do'
    $run.Case = @{ do = 'word-update-fields.js' }
    Assert-Equal 'do: OK' ((Invoke-CaseDo $run 'do').ToString() + ' ' + $run.Detail) 'True do: OK updated'
    Assert-Equal 'do: a case without one goes on' (Invoke-CaseDo (New-Run 'none') 'do') $true
}

# --- a stand-in for the app -----------------------------------------------------

$Fake = @{ ProcessId = 70000; Alive = $false; File = ''; Log = ''; Typed = ''; Dialogs = @(); Chords = @(); Refuses = $true; WritesNothing = $false; SaveFails = $false; LogsOldSave = $false; SaveDialog = $false; FormatPanel = $false; OpenDialog = $false; Session = ''; KeepsRecovery = $true; Second = 0; SecondAlive = $false; SecondDialogs = @(); Scripts = @() }

function Start-Sleep { }
function Test-Windows { return $true }
function Stop-Harness([string]$message) { throw ('stopped: ' + $message) }
function Get-AppExe { return (Join-Path $Work 'fake-app.exe') }
function Get-InstalledVersion { return '0.0.0-selftest' }
function Get-AppProcessIds { return @() }
function Enable-CdpForApps { }

# The second app of an open-twice case lives apart from the first.
function Test-ProcessAlive([int]$processId) {
    if ($Fake.Second -and $processId -eq $Fake.Second) { return $Fake.SecondAlive }
    return $Fake.Alive
}
function Set-Foreground([IntPtr]$window) { return $true }
function Click-WindowCenter([IntPtr]$window) { }
function Click-WindowCorner([IntPtr]$window) { }
function Click-YesButton([IntPtr]$dialog) { return $false }
function Stop-ProcessTree([int]$processId) {
    if ($Fake.Second -and $processId -eq $Fake.Second) {
        $Fake.SecondAlive = $false
        $Fake.SecondDialogs = @()
        return
    }
    $Fake.Alive = $false
}
function Get-Dialogs([int]$processId) {
    if ($Fake.Second -and $processId -eq $Fake.Second) { return $Fake.SecondDialogs }
    return $Fake.Dialogs
}

# The lines a probe of the case answers on a fixed build: each match_N made
# into a line it matches.
function Get-FakeState($case) {
    $lines = @()
    foreach ($pattern in (Get-CaseMatches $case)) {
        $line = $pattern.TrimStart('^').TrimEnd('$').Replace('[0-9]+', '1')
        $lines += [regex]::Replace($line, '\\(.)', '$1')
    }
    return ($lines -join [string][char]10)
}

# The page through the debugging channel: a `do` acts and answers OK, and
# start-click.js opens the recovered document; a probe answers the state.
function Invoke-PageFunction($run, [string]$spec) {
    $name = @($spec -split '\s+')[0]
    $Fake.Scripts += $name
    if ($name -eq 'start-click.js') {
        [System.IO.File]::AppendAllLines((Find-InstanceLog $run.ProcessId), [string[]]@('[RECOVER] load session=1', '[EO] Document ready: docType=word'))
    }
    if ('close-tip.js', 'start-click.js', 'word-update-fields.js', 'sheet-style-border.js', 'sheet-insert-columns.js' -contains $name) { return ('OK ' + $name) }
    return (Get-FakeState $run.Case)
}

function Remove-FakeSession {
    if (-not $Fake.Session) { return }
    $folder = Join-Path (Join-Path (Get-ConfigDir) 'recover') $Fake.Session
    if (Test-Path -LiteralPath $folder) { Remove-Item -LiteralPath $folder -Recurse -Force }
    $Fake.Session = ''
}

# A clean close ends the recovery session of the document: its folder goes.
function Close-Window([IntPtr]$window) {
    $Fake.Alive = $false
    Remove-FakeSession
}

# A kill leaves the recovery session behind, unless the stand-in plays a
# build that loses it.
function Stop-AppAbruptly([int]$processId) {
    $Fake.Alive = $false
    if (-not $Fake.KeepsRecovery) { Remove-FakeSession }
}

# What is typed in the document is recorded in its recovery session; what is
# typed in the Save As or Open dialog is not.
function Send-Text([string]$text) {
    $Fake.Typed += $text
    if ($Fake.SaveDialog -or $Fake.OpenDialog) { return }
    $changes = Get-RecoveryChanges $Fake.Session
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $changes) | Out-Null
    [System.IO.File]::AppendAllText($changes, '"' + $text + '"')
}

# The start screen: the log says how many sessions it got to offer.
function Start-AppEmpty([string]$exe, [string]$folder) {
    $Fake.ProcessId++
    $Fake.Alive = $true
    $Fake.File = ''
    $Fake.Session = ''
    $log = Join-Path (Get-TempRoot) ('js-debug-1700000000001-{0}.log' -f $Fake.ProcessId)
    [System.IO.File]::WriteAllLines($log, [string[]]@('[RECOVER] candidates=' + @(Get-RecoverEntries).Count))
    return $Fake.ProcessId
}

function Get-MainWindow([int]$processId) {
    if ($Fake.Alive) { return [IntPtr]1 }
    return [IntPtr]::Zero
}

function Save-Screenshot([string]$path) {
    [System.IO.File]::WriteAllText($path, 'not a picture')
    return $true
}

# The .docx inputs a fixed build refuses. Current builds open sheet-inside.docx.
$FakeNeverOpens = @('document-cut.docx', 'document-missing.docx', 'document-text.docx', 'encrypted.docx', 'plain-text.docx', 'sheet-inside.docx', 'truncated.docx')

# The error a fixed build refuses the file with, or nothing when it opens it.
function Get-FakeOpenError([string]$name) {
    if ($FakeNeverOpens -contains $name) { return 'This file is not a valid .docx' }
    if ($name -eq 'text-with-nul.txt') { return 'the file is not text' }
    if ($Fake.Refuses -and $name -like '*emoji*.txt') { return 'character above U+FFFF' }
    if ($Fake.Refuses -and $name -eq 'latin1.md') { return 'markdown-not-utf8: the file is not UTF-8' }
    return ''
}

# The backend's line for an open the stand-in refuses.
function Get-FakeFailedLine([string]$name, [string]$openError) {
    if ($name -like '*.md') { return '[OPEN] markdown failed: ' + $openError }
    return '[OPEN] failed file=' + $name + ' error=' + $openError
}

# Writes the log an instance would: a TXT with an emoji and a .md that is not
# UTF-8 are refused with a dialog unless the stand-in plays a build without
# that fix, and a .md opens in the Markdown page, which logs only the
# backend's line.
function Start-App([string]$exe, [string]$file) {
    if ($Fake.Alive -and $file -eq $Fake.File) { return (Start-FakeSecond $file) }
    $Fake.ProcessId++
    $Fake.Alive = $true
    $Fake.File = $file
    $Fake.Typed = ''
    $Fake.Dialogs = @()
    $Fake.Chords = @()
    $Fake.SaveDialog = $false
    $Fake.FormatPanel = $false
    $Fake.Session = '1700000000000-{0}' -f $Fake.ProcessId
    $name = Split-Path -Leaf $file
    $lines = @('[OPEN] success editor_bin=10 bytes media_files=0', ('[RECOVER] begin session=' + $Fake.Session + ' bytes=10'), '[EO] Document ready: docType=word')
    if ($name -like '*.md') { $lines = @('[OPEN] markdown success bytes=10') }
    $openError = Get-FakeOpenError $name
    if ($openError) {
        $lines = @(Get-FakeFailedLine $name $openError)
        $Fake.Dialogs = @(New-Object PSObject -Property @{ Handle = [IntPtr]2; Title = 'Cannot open' })
    }
    # A save logged before Ctrl+S, which the harness must not take for its own.
    if ($Fake.LogsOldSave) { $lines += '[SAVE] markdown success' }
    New-Item -ItemType Directory -Force -Path (Get-TempRoot) | Out-Null
    $log = Join-Path (Get-TempRoot) ('js-debug-1700000000000-{0}.log' -f $Fake.ProcessId)
    [System.IO.File]::WriteAllLines($log, [string[]]$lines)
    $Fake.Log = $log
    return $Fake.ProcessId
}

# A second app on the file the first has open: the backend refuses it and
# shows its dialog.
function Start-FakeSecond([string]$file) {
    $Fake.ProcessId++
    $Fake.Second = $Fake.ProcessId
    $Fake.SecondAlive = $true
    $Fake.SecondDialogs = @(New-Object PSObject -Property @{ Handle = [IntPtr]4; Title = 'Already open' })
    $log = Join-Path (Get-TempRoot) ('js-debug-1700000000002-{0}.log' -f $Fake.Second)
    [System.IO.File]::WriteAllLines($log, [string[]]@('[OPEN] the file is open in another window: ' + $file))
    return $Fake.Second
}

# Ctrl+O on the start screen: the Open dialog. What is typed next is the
# path it opens.
function Open-FakeOpenDialog {
    $Fake.OpenDialog = $true
    $Fake.Typed = ''
    $Fake.Dialogs = @(New-Object PSObject -Property @{ Handle = [IntPtr]5; Title = 'Open' })
}

# Return in the Open dialog: the document opens in the window of the start screen.
function Open-FakeTyped {
    $Fake.OpenDialog = $false
    $Fake.File = $Fake.Typed
    $Fake.Typed = ''
    $Fake.Session = '1700000000001-{0}' -f $Fake.ProcessId
    $log = Find-InstanceLog $Fake.ProcessId
    [System.IO.File]::AppendAllLines($log, [string[]]@('[OPEN] success editor_bin=10 bytes media_files=0', ('[RECOVER] begin session=' + $Fake.Session + ' bytes=10'), '[EO] Document ready: docType=word'))
}

# The Markdown page writes the text it has, the same bytes without an edit,
# and the backend logs how the save went.
function Save-FakeMarkdown {
    if ($Fake.SaveFails) {
        [System.IO.File]::AppendAllLines($Fake.Log, [string[]]@('[SAVE] markdown failed: disk full'))
        return
    }
    $name = Split-Path -Leaf $Fake.File
    $expected = Get-ExpectedFile (Join-Path (Join-Path (Split-Path -Parent $Fake.File) 'source') $name)
    if ($Fake.Typed -and (Test-Path -LiteralPath $expected)) {
        Copy-Item -LiteralPath $expected -Destination $Fake.File -Force
    }
    [System.IO.File]::AppendAllLines($Fake.Log, [string[]]@('[SAVE] markdown success'))
}

# What Ctrl+S leaves on disk: nothing without an edit, else the expected file
# of the case, or a package with the typed text.
function Save-FakeDocument {
    $name = Split-Path -Leaf $Fake.File
    if ($Fake.WritesNothing) { return }
    if ($name -like '*.md') {
        Save-FakeMarkdown
        return
    }
    if (-not $Fake.Refuses -and $name -like '*emoji*.txt') {
        [System.IO.File]::WriteAllBytes($Fake.File, [byte[]](0x0A))
        return
    }
    if (-not $Fake.Typed) { return }
    $expected = Get-ExpectedFile (Join-Path (Join-Path (Split-Path -Parent $Fake.File) 'source') $name)
    if (Test-Path -LiteralPath $expected) {
        Copy-Item -LiteralPath $expected -Destination $Fake.File -Force
        return
    }
    if ($name -like '*.docx') {
        New-Zip $Fake.File @{ 'word/document.xml' = '<w:t>Paragraph 0: the quick brown fox</w:t><w:t>Paragraph 1: the quick brown fox</w:t><w:t>Paragraph 2: the quick brown fox' + $Fake.Typed + '</w:t>' }
        return
    }
    if ($name -like '*.pptx') {
        New-Zip $Fake.File @{ 'ppt/slides/slide1.xml' = '<a:t>Harness slide text' + $Fake.Typed + '</a:t>' }
        return
    }
    if ($name -eq 'gap.ods') {
        $gap = '<table:table-row table:number-rows-repeated="4999"/>'
        New-Zip $Fake.File @{ 'content.xml' = '<text:p>' + $Fake.Typed + '</text:p>' + $gap + '<text:p>after</text:p><table:table-cell office:value="7"/>' }
        return
    }
    if ($name -eq 'items.xlsx' -and $Fake.Scripts -contains 'sheet-insert-columns.js') {
        $sheet = (Read-ZipPart $Fake.File 'xl/worksheets/sheet1.xml').Replace('r="F2"', 'r="J2"')
        $table = '<table ref="A1:J4"><tableColumn name="' + $Fake.Typed + '"/></table>'
        New-Zip $Fake.File @{
            'xl/tables/table1.xml' = $table
            'xl/worksheets/sheet1.xml' = $sheet
            'xl/sharedStrings.xml' = '<t>' + $Fake.Typed + '</t>'
        }
        return
    }
    if ($name -like '*.ods') {
        # Row 1 of the input, and the text typed in the first cell of row 2.
        $first = '<table:table-row><table:table-cell office:value="1234.5"/><table:table-cell><text:p>Harness ODS text</text:p></table:table-cell></table:table-row>'
        $second = '<table:table-row><table:table-cell><text:p>' + $Fake.Typed + '</text:p></table:table-cell></table:table-row>'
        New-Zip $Fake.File @{ 'content.xml' = $first + $second }
        return
    }
    if ($name -like '*.od?') {
        # The text of the input says its format: "Harness ODT text".
        $format = [System.IO.Path]::GetExtension($name).TrimStart('.').ToUpperInvariant()
        $cell = '<table:table-cell office:value="1234.5"/>'
        New-Zip $Fake.File @{ 'content.xml' = $cell + '<text:span>Harness ' + $format + ' text' + $Fake.Typed + '</text:span>' }
        return
    }
    if ($name -eq 'styles.xlsx') {
        # The cells and the styles of the input, kept as a fixed build keeps them.
        $sheet = Read-ZipPart $Fake.File 'xl/worksheets/sheet1.xml'
        $styles = Read-ZipPart $Fake.File 'xl/styles.xml'
        New-Zip $Fake.File @{ 'xl/worksheets/sheet1.xml' = $sheet; 'xl/styles.xml' = $styles; 'xl/sharedStrings.xml' = '<t>Harness styled text</t><t>' + $Fake.Typed + '</t>' }
        return
    }
    $row = '<row r="1"><c r="A1"><v>1234.5</v></c><c r="B1" s="1">  <v>1234.5</v></c><c r="C1" s="2"><v>46086</v></c></row>'
    New-Zip $Fake.File @{ 'xl/worksheets/sheet1.xml' = $row; 'xl/sharedStrings.xml' = '<t>' + $Fake.Typed + '</t>' }
}

# The file name given to the Open or Save As dialog with window messages:
# the stand-in takes it as the name typed and Return.
function Submit-FileDialog([IntPtr]$dialog, [string]$path) {
    $Fake.Typed = $path
    Send-KeyChord ([int[]]@(0x0D))
    return 'set: Edit id 1001'
}

# Ctrl+Shift+S: the panel of formats of Save As, on the document's format.
function Open-FakeFormatPanel {
    $Fake.FormatPanel = $true
}

# Return in the panel: the Save As dialog. What is typed next is the name it
# returns.
function Open-FakeSaveDialog {
    $Fake.FormatPanel = $false
    $Fake.SaveDialog = $true
    $Fake.Typed = ''
    $Fake.Dialogs = @(New-Object PSObject -Property @{ Handle = [IntPtr]3; Title = 'Save As' })
}

# Return in the Save As dialog: a PDF with the text of the document, at the
# path that was typed.
function Save-FakeExport {
    $Fake.SaveDialog = $false
    if ($Fake.WritesNothing) { return }
    $lines = @('1234.5', '1,234.50', '3/5/2026')
    if ($Fake.File -like '*.docx') { $lines = @('Paragraph 0: the quick brown fox jumps over the lazy dog.') }
    New-Pdf $Fake.Typed $lines
}

function Send-KeyChord([int[]]$codes) {
    $chord = Format-Codes $codes
    $Fake.Chords += $chord
    if ($chord -eq '0D' -and $Fake.FormatPanel) {
        Open-FakeSaveDialog
        return
    }
    if ($chord -eq '0D' -and $Fake.SaveDialog) { Save-FakeExport }
    if ($chord -eq '0D' -and $Fake.OpenDialog) { Open-FakeTyped }
    if ($chord -eq '0D') { $Fake.Dialogs = @() }
    if ($chord -eq '11 53') { Save-FakeDocument }
    if ($chord -eq '11 10 53') { Open-FakeFormatPanel }
    if ($chord -eq '11 4F') { Open-FakeOpenDialog }
}

function New-FakeOptions([string]$selection, [string]$inputs, [bool]$control, [string]$outName) {
    $options = New-Options $selection '' $inputs $control $false (Join-Path $Work $outName)
    $options.SaveWait = 1
    return $options
}

function Read-Result($options) {
    return (Get-Content -LiteralPath (Join-Path $options.Out 'result.json') -Raw | ConvertFrom-Json)
}

function Test-FullRun([string]$inputs) {
    $options = New-FakeOptions 'all' $inputs $false 'run-all'
    $status = Invoke-Harness $options
    $result = Read-Result $options
    $notOk = @($result.cases | Where-Object { -not $_.ok } | ForEach-Object { $_.case + '=' + $_.observed })
    # Without pdftotext the two export cases fail, as they would on a runner.
    $wantedStatus = 0
    $wantedNotOk = ''
    if (-not (Find-PdfToText)) {
        $wantedStatus = 1
        $wantedNotOk = 'docx-export-pdf=no-pdftotext xlsx-export-pdf=no-pdftotext'
    }
    Assert-Equal 'all: exit status' $status $wantedStatus
    Assert-Equal 'all: cases in result.json' @($result.cases).Count (Get-ExpectedCaseCounts).Count
    # The cases that ask the page for its state or read the structure of a PDF are for Linux.
    $skipped = @($result.cases | Where-Object { $_.observed -eq 'skipped' } | ForEach-Object { $_.case })
    Assert-Equal 'all: cases skipped on Windows' ($skipped -join ' ') ((Get-ExpectedCaseCounts).Skipped -join ' ')
    Assert-Equal 'all: a skipped case has no folder' (Test-Path -LiteralPath (Join-Path $options.Out 'docx-symbols-export-pdf')) $false
    $export = Join-Path (Join-Path $options.Out 'docx-export-pdf') 'exported.pdf'
    Assert-Equal 'all: the export of a case is a PDF' (Test-PdfHeader $export) $true
    Assert-Equal 'all: cases not ok' ($notOk -join ' ') $wantedNotOk
    Assert-Equal 'all: mode' $result.mode 'normal'
    Assert-Equal 'all: package' $result.package '0.0.0-selftest'
    Assert-Equal 'all: binary_sha256 is the exe' $result.binary_sha256 (Get-Sha256 (Get-AppExe))
    Assert-Equal 'all: date has an offset' ([regex]::IsMatch([string](Get-Content -LiteralPath (Join-Path $options.Out 'result.json') -Raw), '"date": "\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d[+-]\d\d:\d\d"')) $true
    $first = $result.cases[0]
    Assert-Equal 'all: fields of a case' (@($first.PSObject.Properties | ForEach-Object { $_.Name }) -join ' ') 'case ok expected observed detail screenshot seconds'
    Assert-Equal 'all: no screenshot for a case that is ok' ($null -eq $first.screenshot) $true
    Assert-Equal 'all: the log of a case is kept' (Test-Path -LiteralPath (Join-Path (Join-Path $options.Out 'csv-bmp') 'app.log')) $true
    Assert-Equal 'all: the app of the last case was closed' $Fake.Alive $false
    $byName = @{}
    foreach ($case in $result.cases) { $byName[$case.case] = $case.observed }
    Assert-Equal 'all: open-twice, the second app refused' $byName['open-twice'] 'second-refused-open-elsewhere'
    Assert-Equal 'all: Ctrl+O and the Open dialog' $byName['docx-open-dialog'] 'opens'
    Assert-Equal 'all: a probe after Recover' $byName['docx-recover-text'] 'state-as-expected'
    Assert-Equal 'all: a probe after a refused open' $byName['docx-refused-start'] 'state-as-expected'
    Assert-Equal 'all: a do and a probe' $byName['xlsx-cell-style-border-side'] 'state-as-expected'
    Assert-Equal 'all: the probe of a case is kept' (Test-Path -LiteralPath (Join-Path (Join-Path $options.Out 'docx-toc-fields') 'state.txt')) $true
}

function Test-KeysOfACase([string]$inputs) {
    $options = New-FakeOptions 'xlsx-save-zip' $inputs $false 'run-keys'
    $status = Invoke-Harness $options
    Assert-Equal 'keys: exit status' $status 0
    Assert-Equal 'keys: chords sent for xlsx-save-zip' ($Fake.Chords -join ', ') '11 24, 28, 0D, 11 53'
}

# A Markdown case presses Edit with its keys, four Shift+Tab (10 09) and Space
# (20), before the keys of the case: ten lone Shift (10) and Ctrl+End.
function Test-ButtonOfACase([string]$inputs) {
    $options = New-FakeOptions 'md-utf8' $inputs $false 'run-button'
    $status = Invoke-Harness $options
    $edit = '10 09, 10 09, 10 09, 10 09, 20'
    $shifts = @(1..10 | ForEach-Object { '10' }) -join ', '
    Assert-Equal 'button: exit status' $status 0
    Assert-Equal 'button: chords sent for md-utf8' ($Fake.Chords -join ', ') ($edit + ', ' + $shifts + ', 11 23, 11 53')
    Assert-Equal 'button: labels match case' (Get-ButtonKeys 'edit') ''
    $run = New-Run 'button'
    $run.Case = @{ button = 'Nope' }
    Press-CaseButton $run
    Assert-Equal 'button: one without keys is noted' $run.Detail 'button Nope: not pressed'
}

function Test-FailingRun([string]$inputs) {
    $Fake.WritesNothing = $true
    $options = New-FakeOptions 'txt-crlf' $inputs $false 'run-fail'
    $status = Invoke-Harness $options
    $Fake.WritesNothing = $false
    $only = (Read-Result $options).cases[0]
    Assert-Equal 'fail: exit status' $status 1
    Assert-Equal 'fail: observed' $only.observed 'save-not-written'
    Assert-Equal 'fail: ok' $only.ok $false
    Assert-Equal 'fail: screenshot path' $only.screenshot 'txt-crlf/screen.png'
}

function Get-MarkdownSaveOutcome([string]$inputs, [string]$outName) {
    $options = New-FakeOptions 'md-mixed-eol' $inputs $false $outName
    $status = Invoke-Harness $options
    return ('{0} {1}' -f $status, (Read-Result $options).cases[0].observed)
}

# md-mixed-eol is ok only with a save logged after its Ctrl+S.
function Test-MarkdownSaveOutcomes([string]$inputs) {
    Assert-Equal 'md save: same bytes, logged' (Get-MarkdownSaveOutcome $inputs 'run-md-unchanged') '0 saved-unchanged'
    $Fake.SaveFails = $true
    Assert-Equal 'md save: failed' (Get-MarkdownSaveOutcome $inputs 'run-md-failed') '1 save-failed'
    $Fake.SaveFails = $false
    $Fake.WritesNothing = $true
    $Fake.LogsOldSave = $true
    Assert-Equal 'md save: only an old save in the log' (Get-MarkdownSaveOutcome $inputs 'run-md-old-line') '1 save-not-written'
    $Fake.WritesNothing = $false
    $Fake.LogsOldSave = $false
}

function Test-ExportNotWritten([string]$inputs) {
    $Fake.WritesNothing = $true
    $options = New-FakeOptions 'docx-export-pdf' $inputs $false 'run-no-export'
    $status = Invoke-Harness $options
    $Fake.WritesNothing = $false
    $only = (Read-Result $options).cases[0]
    Assert-Equal 'no export: exit status' $status 1
    Assert-Equal 'no export: observed' $only.observed 'export-not-written'
    # Ctrl+Shift+S opens the panel of formats, Return there the dialog, Return in it the save.
    Assert-Equal 'no export: keys' ($Fake.Chords -join ', ') '11 10 53, 0D, 0D'
}

function Test-RecoveryRun([string]$inputs) {
    $options = New-FakeOptions 'docx-recover' $inputs $false 'run-recover'
    $status = Invoke-Harness $options
    $only = (Read-Result $options).cases[0]
    Assert-Equal 'recover: exit status' $status 0
    Assert-Equal 'recover: observed' $only.observed 'recovery-offered'
    Assert-Equal 'recover: the detail has the log line' $only.detail.Contains('[RECOVER] candidates=1') $true
    Assert-Equal 'recover: the log of the second instance is kept' (Test-Path -LiteralPath (Join-Path (Join-Path $options.Out 'docx-recover') 'app-restart.log')) $true
    Assert-Equal 'recover: the second instance was closed' $Fake.Alive $false
    Assert-Equal 'recover: the recovery folder is left empty' @(Get-RecoverEntries).Count 0
    $Fake.KeepsRecovery = $false
    $options = New-FakeOptions 'docx-recover' $inputs $false 'run-recover-lost'
    $status = Invoke-Harness $options
    $Fake.KeepsRecovery = $true
    Assert-Equal 'lost recovery: observed and exit status' ((Read-Result $options).cases[0].observed + ' ' + $status) 'recovery-not-offered 1'
}

function Test-ControlRun([string]$inputs) {
    $Fake.Refuses = $false
    $options = New-FakeOptions 'txt-emoji' $inputs $true 'run-control'
    $status = Invoke-Harness $options
    $Fake.Refuses = $true
    $result = Read-Result $options
    Assert-Equal 'control: exit status' $status 0
    Assert-Equal 'control: mode' $result.mode 'control'
    Assert-Equal 'control: observed' $result.cases[0].observed 'opens-empty'
}

function Test-BadInputs([string]$inputs) {
    $copy = Join-Path $Work 'inputs-bad'
    Copy-Item -LiteralPath $inputs -Destination $copy -Recurse
    [System.IO.File]::WriteAllText((Join-Path (Join-Path $copy 'txt-crlf') 'crlf.txt'), 'changed')
    Remove-Item -LiteralPath (Join-Path (Join-Path $copy 'txt-html') 'expected-html.txt')
    foreach ($name in 'txt-crlf', 'txt-html', 'no-such-case') {
        $options = New-FakeOptions $name $copy $false ('run-bad-' + $name)
        $status = Invoke-Harness $options
        $observed = (Read-Result $options).cases[0].observed
        $wanted = 'no-input'
        if ($name -eq 'no-such-case') { $wanted = 'bad-case-file' }
        Assert-Equal ('bad input: ' + $name) ($observed + ' ' + $status) ($wanted + ' 1')
    }
}

function Test-RefusesBusyMachine([string]$inputs) {
    $recover = Join-Path (Get-ConfigDir) 'recover'
    New-Item -ItemType Directory -Force -Path (Join-Path $recover '1000-1') | Out-Null
    $message = ''
    try { [void](Invoke-Harness (New-FakeOptions 'txt-crlf' $inputs $false 'run-busy')) } catch { $message = $_.Exception.Message }
    Remove-Item -LiteralPath $recover -Recurse -Force
    Assert-Equal 'refuses to start with recovery entries' $message.StartsWith('stopped: ') $true
}

# --- upgrade.ps1, with the app replaced by stubs --------------------------------------

# The functions of upgrade.ps1 are dot-sourced inside each of these, so
# they and the stubs after them stay in that function and replace none of
# the fakes above.

# A new version that never gets a window, in a round that removes the
# recovery folder: the checks of recovery are expected to fail there anyway.
function Test-UpgradeStartFailed {
    . (Join-Path $PSScriptRoot 'upgrade.ps1')
    function Write-Log([string]$message) { }
    function Start-RunApp($run, [bool]$withDocument) { return $false }
    $Upgrade.Lose = 'recover'
    $Upgrade.RoundOut = Join-Path $Work 'upgrade-recover'
    Test-StartScreen @{ killed = (Join-Path $Work 'killed.docx') } 'sha'
    $checks = $Upgrade.Checks -join ' '
    Assert-Equal 'upgrade: a new version that does not start fails the round' ($Upgrade.Unexpected -gt 0) $true
    foreach ($name in 'started', 'recover-offered', 'recover-text', 'recent-kept', 'setting-kept', 'log-in-cache') {
        Assert-Equal ('upgrade: ' + $name + ' is recorded as failed') $checks.Contains('"check": "' + $name + '", "ok": false') $true
    }
}

# recent-files.json of the new version with these entries, in this order.
function Set-RecentStore([string]$toId, [string[]]$paths) {
    $dir = Join-Path $env:APPDATA $toId
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $entries = @($paths | ForEach-Object { '{"path": ' + (ConvertTo-JsonString $_) + ', "opened_at": 1}' })
    $text = '{"enabled": true, "files": [' + ($entries -join ', ') + ']}'
    [System.IO.File]::WriteAllText((Join-Path $dir 'recent-files.json'), $text)
}

# The recent-kept check of a start whose recent files are STORED. Recover
# and its Save As put recent-a.docx back in the list, so a check made after
# them would not see it lost.
function Get-RecentKeptCheck([string[]]$stored) {
    . (Join-Path $PSScriptRoot 'upgrade.ps1')
    function Write-Log([string]$message) { }
    function Start-RunApp($run, [bool]$withDocument) {
        $run.ProcessId = 4242
        return $true
    }
    function Find-InstanceLog([int]$processId) { return $startLog }
    function Get-RecoveredText($run) {
        Set-RecentStore $Upgrade.ToId @($documents['recent-a'], $documents['killed'], $documents['recent-b'])
        return 'recovered'
    }
    function Save-Screenshot([string]$path) { return $true }
    function Save-RunLog($run, [string]$name) { }
    function Dismiss-Dialogs([int]$processId) { }
    function Close-App([int]$processId) { return 'closed' }
    $Upgrade.ToId = 'org.euro-office.lite'
    $Upgrade.RoundOut = Join-Path $Work 'upgrade-keep'
    $Upgrade.Python = Find-Python
    $startLog = Join-Path $Work 'upgrade-start.log'
    [System.IO.File]::WriteAllLines($startLog, [string[]]@('[RECOVER] candidates=1'))
    $documents = @{}
    foreach ($name in 'recent-a', 'recent-b', 'killed') {
        $documents[$name] = Join-Path $Work ($name + '.docx')
        [System.IO.File]::WriteAllText($documents[$name], 'stand-in')
    }
    Set-RecentStore $Upgrade.ToId @($stored | ForEach-Object { $documents[$_] })
    Test-StartScreen $documents 'sha'
    return @($Upgrade.Checks | Where-Object { $_.Contains('"check": "recent-kept"') })[0]
}

function Test-UpgradeRecentKept {
    $check = Get-RecentKeptCheck @('killed', 'recent-b')
    Assert-Equal 'upgrade: recent-kept sees recent-a.docx lost, before Recover adds it back' $check.Contains('"ok": false') $true
    Assert-Equal 'upgrade: recent-kept names what is missing' $check.Contains('missing: recent-a.docx') $true
    $check = Get-RecentKeptCheck @('killed', 'recent-b', 'recent-a')
    Assert-Equal 'upgrade: recent-kept with the three documents' $check.Contains('"ok": true') $true
}

# --- backup.ps1 and restore.ps1, as scripts, on a config folder of the test --------

function Invoke-Script([string]$name, [string]$argument) {
    $shell = [System.Diagnostics.Process]::GetCurrentProcess().MainModule.FileName
    $output = & $shell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot $name) $argument
    return ($LASTEXITCODE.ToString() + ' ' + (@($output) -join ' | '))
}

function Test-BackupRestore {
    $config = Get-ConfigDir
    $backup = Join-Path $Work 'backup'
    New-Item -ItemType Directory -Force -Path (Join-Path (Join-Path $config 'recover') '1000-1') | Out-Null
    [System.IO.File]::WriteAllText((Join-Path (Join-Path (Join-Path $config 'recover') '1000-1') 'Editor.bin'), 'DOCY')
    [System.IO.File]::WriteAllText((Join-Path $config 'recent-files.json'), '[]')
    Assert-Equal 'backup' (Invoke-Script 'backup.ps1' $backup).StartsWith('0 saved 4 paths') $true
    Assert-Equal 'entries saved' ((Read-Lines (Join-Path $backup 'entries.txt')) -join ' ') 'recover recent-files.json'
    Remove-Item -LiteralPath (Join-Path $config 'recover') -Recurse -Force
    [System.IO.File]::WriteAllText((Join-Path $config 'recent-files.json'), '["changed"]')
    [System.IO.File]::WriteAllText((Join-Path $config '.window-state.json'), '{}')
    Assert-Equal 'restore' (Invoke-Script 'restore.ps1' $backup).StartsWith('0 restored 4 paths') $true
    Assert-Equal 'restored file' ([System.IO.File]::ReadAllText((Join-Path $config 'recent-files.json'))) '[]'
    Assert-Equal 'restored folder' (Test-Path -LiteralPath (Join-Path (Join-Path (Join-Path $config 'recover') '1000-1') 'Editor.bin')) $true
    Assert-Equal 'an entry that was not there is removed' (Test-Path -LiteralPath (Join-Path $config '.window-state.json')) $false
    Add-Content -LiteralPath (Join-Path (Join-Path (Join-Path $backup 'state') 'recover') '1000-1\Editor.bin'.Replace('\', [System.IO.Path]::DirectorySeparatorChar)) -Value 'x'
    Assert-Equal 'restore tells a damaged backup' (Invoke-Script 'restore.ps1' $backup).StartsWith('1 ') $true
    Assert-Equal 'restore without a backup' (Invoke-Script 'restore.ps1' (Join-Path $Work 'none')).StartsWith('2 ') $true
    Remove-Item -LiteralPath (Join-Path $config 'recover') -Recurse -Force
}

function Get-TestInputs([string]$inputs) {
    if ($inputs) { return (Resolve-FullPath $inputs) }
    $python = Find-Python
    if (-not $python) { throw 'no Python: give a folder made by gen/mkinputs.py with -Inputs' }
    $made = Join-Path $Work 'inputs'
    & $python -I (Join-Path (Join-Path $HarnessDir 'gen') 'mkinputs.py') $made | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'gen/mkinputs.py failed' }
    return $made
}

New-Item -ItemType Directory -Force -Path $Work | Out-Null
[System.IO.File]::WriteAllText((Join-Path $Work 'fake-app.exe'), 'stand-in')
# The config and temp folders of the test, so the user's own state is never
# read or changed: the logs of the stand-in go to the temp folder of the app.
$env:APPDATA = Join-Path $Work 'appdata'
$env:LOCALAPPDATA = Join-Path $Work 'localappdata'
New-Item -ItemType Directory -Force -Path (Get-ConfigDir) | Out-Null
$TestInputs = Get-TestInputs $GivenInputs

Test-Scripts
Test-ProcessImage
Test-CaseFiles
Test-Keys
Test-FirstRunScreens
Test-ShellPanels
Test-ByteChecks
Test-ZipChecks $TestInputs
Test-PdfChecks
Test-RecoverySignals
Test-Json
Test-InstanceLogs
Test-CdpKeys
Test-ProbeParts
Test-OpenSignals
Test-FullRun $TestInputs
Test-KeysOfACase $TestInputs
Test-ButtonOfACase $TestInputs
Test-FailingRun $TestInputs
Test-MarkdownSaveOutcomes $TestInputs
Test-ExportNotWritten $TestInputs
Test-RecoveryRun $TestInputs
Test-ControlRun $TestInputs
Test-BadInputs $TestInputs
Test-RefusesBusyMachine $TestInputs
Test-BackupRestore
Test-UpgradeStartFailed
Test-UpgradeRecentKept

Remove-Item -LiteralPath $Work -Recurse -Force
if ($Failures.Count -gt 0) {
    Write-Output ($Failures.Count.ToString() + ' checks failed')
    exit 1
}
Write-Output 'every check passed'
exit 0
