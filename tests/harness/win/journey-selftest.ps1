# Offline checks of the journey-only overrides. No app, WebSocket or desktop input.
. (Join-Path $PSScriptRoot 'journey.ps1') -Operation open -AppPid 101

function Stop-Journey([string]$reason) { throw $reason }
function Assert-Blocked([string]$reason, [scriptblock]$operationToTest) {
    try { & $operationToTest | Out-Null } catch {
        if ($_.Exception.Message -ceq $reason) { return }
        throw
    }
    throw ('expected ' + $reason)
}

function Get-CdpPort { return 9222 }
function Get-NetTCPConnection { return @{ LocalAddress = '127.0.0.1'; OwningProcess = 102 } }
function Get-OwnBrowserProcesses { return @{ ParentProcessId = 101; ProcessId = 102 } }
function Get-CdpPages { return $targets }

$one = @{ id = 'AA'; webSocketDebuggerUrl = 'ws://127.0.0.1:9222/devtools/page/AA' }
$other = @{ id = 'BB'; webSocketDebuggerUrl = 'ws://127.0.0.1:9222/devtools/page/BB' }
$targets = @($one)
if ((Wait-CdpPage).id -cne 'AA' -or $PageBinding -cnotmatch '^[A-F0-9]{64}$') { throw 'not bound at open' }
$Operation = 'edit'
if ((Wait-CdpPage).id -cne 'AA') { throw 'same page rejected' }
$targets = @($one, $other)
Assert-Blocked 'wrong-page-count' { Wait-CdpPage }
$targets = @($other)
Assert-Blocked 'cdp-target-changed' { Wait-CdpPage }
$targets = @(@{ id = 'AA'; webSocketDebuggerUrl = 'ws://localhost:9222/devtools/page/AA' })
Assert-Blocked 'cdp-target-changed' { Wait-CdpPage }
$targets = @(@{ id = 'AA'; webSocketDebuggerUrl = 'ws://127.0.0.1:9223/devtools/page/AA' })
Assert-Blocked 'invalid-cdp-target' { Wait-CdpPage }
$targets = @($one)
$PageBinding = ''
Assert-Blocked 'cdp-target-changed' { Wait-CdpPage }

function Start-Sleep { }
function Send-Keys { throw 'keyboard fallback' }
function Send-Text { throw 'keyboard fallback' }
function Set-Foreground { throw 'foreground fallback' }
function Get-Dialogs { return @{ Handle = [IntPtr]42 } }
function Test-Dialog { return $dialogOpen }
function Wait-Until($seconds, $condition) { return (& $condition) }
function Submit-FileDialog { return $submission }
$run = @{ ProcessId = 101 }
$file = Join-Path $PSScriptRoot 'synthetic-journey-test.pdf'
$dialogOpen = $true
$submission = 'no visible Edit'
Assert-Blocked 'unexpected-save-dialog' { Answer-SaveDialogs $run }
Assert-Blocked 'wrong-dialog-owner' { Complete-FileDialog $run 43 $file }
Assert-Blocked 'dialog-submit-failed' { Complete-FileDialog $run 42 $file }
$submission = 'set: Edit id 0'
Assert-Blocked 'dialog-still-open' { Complete-FileDialog $run 42 $file }
$dialogOpen = $false
if (-not (Complete-FileDialog $run 42 $file)) { throw 'valid dialog rejected' }
Write-Output 'OK journey page binding and owned file dialog'
