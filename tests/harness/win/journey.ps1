# One bounded operation against the process owned by journey_windows.py.
param(
    [string]$Operation,
    [string]$Document,
    [int]$AppPid,
    [string]$Value,
    [string]$PageBinding
)

# Use Windows PowerShell's own NetTCPIP and CIM modules when invoked via pwsh.
$env:PSModulePath = [Environment]::GetEnvironmentVariable('PSModulePath', 'Machine')
. (Join-Path $PSScriptRoot 'run.ps1')
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)

function Stop-Journey([string]$reason) {
    [Console]::Out.WriteLine($reason)
    exit 3
}

# Never send the case's keys to the desktop if the debugging channel fails.
function Get-PageInput {
    if ($env:HARNESS_PAGE_INPUT -ne 'cdp' -or -not (Test-PageChannel)) { Stop-Journey 'cdp-required' }
    return 'cdp'
}

# Override the shared connection selector in this process. Every new socket
# must use the sole page approved at open, including reconnects within an action.
function Wait-CdpPage {
    $listeners = @(Get-NetTCPConnection -LocalPort (Get-CdpPort) -State Listen -ErrorAction SilentlyContinue)
    $browser = @(Get-OwnBrowserProcesses | Where-Object { $_.ParentProcessId -eq $AppPid })
    if ($listeners.Count -ne 1 -or $browser.Count -ne 1 -or
        $listeners[0].LocalAddress -ne '127.0.0.1' -or $listeners[0].OwningProcess -ne $browser[0].ProcessId) {
        Stop-Journey 'wrong-cdp-owner'
    }
    $pages = @(Get-CdpPages)
    if ($pages.Count -ne 1) { Stop-Journey 'wrong-page-count' }
    $page = $pages[0]
    $id = [string]$page.id
    $url = [string]$page.webSocketDebuggerUrl
    $suffix = ':{0}/devtools/page/{1}' -f (Get-CdpPort), $id
    if ($id -notmatch '^[a-z0-9_-]+$' -or
        $url -cnotin (('ws://127.0.0.1' + $suffix), ('ws://localhost' + $suffix))) {
        Stop-Journey 'invalid-cdp-target'
    }
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($id + ' ' + $url)
        $digest = [BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-', '')
    } finally {
        $sha.Dispose()
    }
    if (-not $script:PageBinding -and $Operation -in 'open', 'reopen') { $script:PageBinding = $digest }
    if ($digest -cne $script:PageBinding) { Stop-Journey 'cdp-target-changed' }
    return $page
}

function Confirm-JourneyPage {
    Enable-CdpForApps
    try { Connect-Cdp $AppPid } catch { Stop-Journey 'cdp-connection-failed' }
}

# Only the one export dialog of the owned process may receive file input.
function Complete-FileDialog($run, [IntPtr]$dialog, [string]$path) {
    Start-Sleep -Seconds 1
    $owned = @(Get-Dialogs $run.ProcessId)
    if ($owned.Count -ne 1 -or $owned[0].Handle -ne $dialog -or $run.ProcessId -ne $AppPid) {
        Stop-Journey 'wrong-dialog-owner'
    }
    if (Test-Path -LiteralPath $path) { Stop-Journey 'export-existing' }
    $outcome = Submit-FileDialog $dialog $path
    if (-not $outcome.StartsWith('set:')) { Stop-Journey 'dialog-submit-failed' }
    if (-not (Wait-Until 10 { -not (Test-Dialog $run.ProcessId) })) { Stop-Journey 'dialog-still-open' }
    return $true
}

function Answer-SaveDialogs($run) {
    if (Test-Dialog $run.ProcessId) { Stop-Journey 'unexpected-save-dialog' }
}

function Save-JourneyScreenshot($run) {
    Send-PageKeys $run 'Escape'
    Start-Sleep -Seconds 1
    $window = Get-MainWindow $AppPid
    if ([EolNative]::ProcessOf($window) -ne $AppPid -or (Test-Dialog $AppPid)) {
        Stop-Journey 'unexpected-window'
    }
    # Capture only the verified WebView, even when a desktop window overlaps it.
    $image = Invoke-Cdp 'Page.captureScreenshot' @{ format = 'png'; fromSurface = $true }
    if ([EolNative]::ProcessOf($window) -ne $AppPid) { Stop-Journey 'window-changed' }
    [IO.File]::WriteAllBytes((Join-Path $run.Dir 'reopened.png'), [Convert]::FromBase64String($image.data))
    [IO.File]::WriteAllText((Join-Path $run.Dir 'window.txt'), "$AppPid $window")
}

# Read the presentation canvas only. The shared CDP click runs this after
# dismissing the tip, before the single Ctrl+End and text input.
$SlidePointScript = @'
(function () {
  var frame = document.querySelector('iframe[name="frameEditor"]'), w = frame.contentWindow;
  var canvas = w.document.getElementById('id_viewer'), view = canvas.getBoundingClientRect();
  var slide = w.Asc.editor.WordControl.m_oDrawingDocument.SlideCurrectRect;
  var box = frame.getBoundingClientRect();
  if (![slide.left, slide.right, slide.top, slide.bottom].every(Number.isFinite) ||
      !(slide.left < slide.right && slide.top < slide.bottom)) throw Error("invalid slide");
  var u = (slide.left + slide.right) / 2, v = (slide.top + slide.bottom) / 2;
  var x = Math.round(box.left + view.left + u), y = Math.round(box.top + view.top + v);
  if (!(u > 0 && u < view.width && v > 0 && v < view.height &&
        x > box.left && x < box.right && y > box.top && y < box.bottom &&
        x > 0 && x < innerWidth && y > 0 && y < innerHeight &&
        document.elementFromPoint(x, y) === frame)) throw Error("slide not visible");
  return x + " " + y;
})()
'@

function Invoke-JourneyAction {
    if ($Operation -eq 'info') {
        if (@(Get-AppProcessIds).Count -or (Get-PackageFamily)) { Stop-Journey 'app-unavailable' }
        if (-not (Wait-Until 20 { @(Get-OwnBrowserProcesses).Count -eq 0 })) { Stop-Journey 'browser-still-running' }
        $active = [Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners()
        if ($active.Port -contains (Get-CdpPort)) { Stop-Journey 'cdp-port-busy' }
        $info = @{ exe = Get-AppExe; version = Get-InstalledVersion; arguments = Get-CdpBrowserArguments }
        [Console]::Out.WriteLine((ConvertTo-Json $info -Compress))
        return
    }
    Initialize-Native
    $process = Get-Process -Id $AppPid -ErrorAction SilentlyContinue
    if (-not $process) { Stop-Journey 'editor-exited' }
    Test-RunningBinary $process (Get-AppExe)
    if ($Operation -eq 'unique') {
        $owners = @(Get-AppProcessIds)
        if ($owners.Count -ne 1 -or $owners[0] -ne $AppPid) { Stop-Journey 'app-unavailable' }
        return
    }
    if ($Operation -eq 'close') {
        $window = Get-MainWindow $AppPid
        if ([EolNative]::ProcessOf($window) -ne $AppPid) { Stop-Journey 'no-editor-window' }
        Close-Window $window
        return
    }
    $kind = [IO.Path]::GetExtension($Document).TrimStart('.')
    $run = New-Run $kind
    $run.Doc = $Document
    $run.Dir = Split-Path -Parent $Document
    $run.ProcessId = $AppPid
    $LaunchedAt[$AppPid] = ([DateTimeOffset]$process.StartTime).ToUnixTimeMilliseconds()
    if ($Operation -in 'open', 'reopen') {
        if (-not (Wait-Until 60 { Test-MainWindow $AppPid })) { Stop-Journey 'no-editor-window' }
        if ((Wait-Open $run 120) -ne 'ready') { Stop-Journey 'document-not-ready' }
        Start-Sleep -Seconds 5
        if ($process.HasExited) { Stop-Journey 'editor-exited' }
        Confirm-JourneyPage
        [Console]::Out.WriteLine($script:PageBinding)
        return
    }
    $run.Log = Find-InstanceLog $AppPid
    if (-not $run.Log) { Stop-Journey 'missing-instance-log' }
    Confirm-JourneyPage
    switch ($Operation) {
        'edit' {
            $run.Case = @{ keys_before = 'ctrl+End'; type = (' Edit' + $Value) }
            if ($kind -eq 'pptx') { $PagePointScript = $SlidePointScript }
            if ($kind -eq 'xlsx') {
                $run.Case = @{ keys_before = 'ctrl+Home'; type = '47'; keys_after = 'Return' }
            }
            if (-not (Edit-Document $run)) { Stop-Journey 'edit-blocked' }
        }
        'save' {
            $run.ShaBefore = $Value
            $saved = Save-Document @{ SaveWait = 30 } $run -StrictKeys
            if ($saved -eq 'save-key-failed') { exit 4 }
            if ($saved -eq 'save-not-written') { exit 5 }
            if ($saved -ne 'saved') { Stop-Journey $saved }
        }
        'probe' {
            $spec = 'journey.js ' + $kind
            if ($kind -eq 'docx') { $spec = 'word-text.js' }
            try { $answer = Invoke-PageFunction $run $spec } catch { Stop-Journey 'probe-unavailable' }
            if ($answer -like 'PROBE-ERROR*') { Stop-Journey 'probe-unavailable' }
            [Console]::Out.WriteLine($answer)
        }
        'read' { try { Save-JourneyScreenshot $run } catch { Stop-Journey 'capture-failed' } }
        'export' {
            $pdf = Join-Path $run.Dir 'export.pdf'
            $outcome = Save-AsPdf $run $pdf -Fresh
            if ($outcome -ne 'exported') { Stop-Journey $outcome }
        }
        default { throw 'unknown action' }
    }
    if ($process.HasExited) { Stop-Journey 'editor-exited' }
}

if ($MyInvocation.InvocationName -eq '.') { return }
try {
    Invoke-JourneyAction
} finally {
    Close-Cdp
}
