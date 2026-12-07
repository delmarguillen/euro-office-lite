# probe.ps1: what the Windows harness asks the page through the debugging
# channel of cdp.ps1: the probes and the `do` of ..\probes, and the tip of a
# fresh profile.
# Dot-sourced by run.ps1, never run on its own. Kept in ASCII, like lib.ps1.

# --- probes and `do` --------------------------------------------------------------

# The JavaScript that calls the function of FILE with (ARGS, editor, its
# window, need) and gives its lines as text, as probe_expression of run.sh
# writes it. need throws naming what the page lacks.
$ProbeHead = @'
(function () {
  function need(root, path) {
    if (root === null || root === undefined) throw new Error("no editor in the page");
    var names = path.split("."), value = root, i;
    for (i = 0; i < names.length; i++) {
      if (value === null || value === undefined || !(names[i] in Object(value))) {
        throw new Error("no " + names.slice(0, i + 1).join(".") + " in the page: this probe was written for another sdkjs");
      }
      value = value[names[i]];
    }
    return value;
  }
  try {
    var frame = document.querySelector('iframe[name="frameEditor"]');
    var win = frame ? frame.contentWindow : null;
    var editor = win && win.Asc && win.Asc.editor ? win.Asc.editor : null;
    var out = (
'@
$ProbeTail = @'
    return typeof out === "string" ? out : out.join("\n");
  } catch (e) {
    return "PROBE-ERROR " + (e && e.message ? e.message : e);
  }
})()
'@

# SPEC is "FILE ARGS", FILE a function in ..\probes. Nothing when there is no such file.
function Get-ProbeExpression([string]$spec) {
    $words = @($spec -split '\s+' | Where-Object { $_ })
    $file = Join-Path (Join-Path $HarnessDir 'probes') $words[0]
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { return '' }
    $arguments = @($words | Select-Object -Skip 1 | ForEach-Object { ConvertTo-JsonString $_ })
    $newline = [string][char]10
    $body = [System.IO.File]::ReadAllText($file, [System.Text.Encoding]::UTF8)
    $call = '    )([' + ($arguments -join ', ') + '], editor, win, need);'
    return ($ProbeHead + $newline + $body + $newline + $call + $newline + $ProbeTail)
}

# The answer of the function SPEC names, evaluated in the page of the case.
function Invoke-PageFunction($run, [string]$spec) {
    $expression = Get-ProbeExpression $spec
    if (-not $expression) { throw ('no probe probes/' + @($spec -split '\s+')[0]) }
    return (Invoke-PageScript $run $expression)
}

# Seconds a `do` is tried again while the page is not listed or the function
# throws because what it acts on is not there yet; as DO_SECONDS of run.sh.
$DoSeconds = 30
$DoErrorSeconds = 10

# Evaluates the function the case names in KEY (do, do_after_restart), which
# must answer a text that starts with OK. False, with the outcome set, when
# it does not.
function Invoke-CaseDo($run, [string]$key) {
    $spec = Get-CaseValue $run.Case $key
    if (-not $spec) { return $true }
    $limit = $DoSeconds
    $answer = ''
    $problem = ''
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        try {
            $answer = [string](Invoke-PageFunction $run $spec)
            $problem = ''
        } catch {
            $problem = $_.Exception.Message
        }
        if ($answer.StartsWith('OK')) { break }
        if ($answer) { $limit = $DoErrorSeconds }
        if ($watch.Elapsed.TotalSeconds -ge $limit) { break }
        Start-Sleep -Seconds 1
    }
    if ($answer.StartsWith('OK')) {
        Add-Note $run ($key + ': ' + $answer)
        return $true
    }
    $run.Observed = 'do-failed'
    if (-not $answer) { $run.Observed = 'probe-failed' }
    if (-not $problem) { $problem = $answer }
    Add-Note $run ($key + ': ' + $problem)
    return $false
}

# The match_N of the case that no line of LINES has.
function Get-StateMissing($case, $lines) {
    return @(Get-CaseMatches $case | Where-Object { -not (Test-LineMatch $lines $_) })
}

# Evaluates the probe of the case until every match_N is in a line of what it
# answers, for probe_seconds at most (30 by default). The last answer stays
# in the folder of the case as state.txt.
function Invoke-CaseProbe($run) {
    $matchesOfCase = @(Get-CaseMatches $run.Case)
    if ($matchesOfCase.Count -eq 0) {
        $run.Observed = 'bad-case-file'
        Add-Note $run 'a probe needs a match_N'
        return
    }
    $seconds = 30
    $given = Get-CaseValue $run.Case 'probe_seconds'
    if ($given) { $seconds = [int]$given }
    $spec = Get-CaseValue $run.Case 'probe'
    $state = Join-Path $run.Dir 'state.txt'
    $answered = $false
    $missing = @()
    $problem = ''
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $answer = ''
        try {
            $answer = [string](Invoke-PageFunction $run $spec)
        } catch {
            $problem = $_.Exception.Message
        }
        if ($answer -and -not $answer.StartsWith('PROBE-ERROR')) {
            $answered = $true
            [System.IO.File]::WriteAllText($state, $answer + [char]10, (New-Object System.Text.UTF8Encoding($false)))
            $missing = @(Get-StateMissing $run.Case @($answer -split '\r?\n'))
            if ($missing.Count -eq 0) { break }
        } elseif ($answer) {
            $problem = $answer
        }
        if ($watch.Elapsed.TotalSeconds -ge $seconds) { break }
        Start-Sleep -Seconds 1
    }
    if (-not $answered) {
        $run.Observed = 'probe-failed'
        Add-Note $run ('probe: ' + $problem)
        return
    }
    Add-Note $run ('state: {0} lines' -f @(Read-Lines $state).Count)
    if ($missing.Count -eq 0) {
        $run.Observed = 'state-as-expected'
        return
    }
    $run.Observed = 'state-mismatch'
    Add-Note $run ('not found: ' + ($missing -join ', '))
}

function Test-CaseHasEdit($case) {
    foreach ($key in 'keys_before', 'type', 'keys_after', 'button') {
        if (Get-CaseValue $case $key) { return $true }
    }
    return $false
}

# open-probe on a document that opened: the keys of the case, its `do`, then the probe.
function Probe-Document($run) {
    if ((Test-CaseHasEdit $run.Case) -and -not (Edit-Document $run)) {
        $run.Observed = 'not-in-foreground'
        return
    }
    if (-not (Invoke-CaseDo $run 'do')) { return }
    Invoke-CaseProbe $run
}

# refused-probe: the open was refused with its dialog and the file is as it
# was. With the dialog closed, the probe says what the page shows.
function Probe-AfterRejection($run) {
    if ((Get-CaseValue $run.Case 'action') -ne 'refused-probe') { return }
    if ($run.Observed -ne 'rejected-with-dialog') { return }
    Dismiss-Dialogs $run.ProcessId
    if (-not (Wait-Until 10 { -not (Test-Dialog $run.ProcessId) })) { Add-Note $run 'the dialog is still there' }
    Invoke-CaseProbe $run
}

# edit-kill-recover with a probe: do_after_restart presses Recover on the
# start screen of the app started after the kill, the document opens in its
# editor and the probe asks it for the text.
function Recover-AndProbe($run) {
    if (-not (Get-CaseValue $run.Case 'probe')) { return }
    if (-not (Invoke-CaseDo $run 'do_after_restart')) { return }
    $log = Find-InstanceLog $run.ProcessId
    $ready = Wait-Until 120 { (Read-SharedText $log).Contains('Document ready') }
    if ($log) { Copy-Item -LiteralPath $log -Destination (Join-Path $run.Dir 'app-restart.log') -Force }
    if (-not $ready) {
        $run.Observed = 'recovery-not-opened'
        Add-Note $run ('log: ' + (Get-LogLine $log '\[RECOVER\] load|\[OPEN\] failed'))
        return
    }
    # The recorded changes are applied after the editor says it is ready.
    Start-Sleep -Seconds 3
    Invoke-CaseProbe $run
    Copy-Item -LiteralPath $log -Destination (Join-Path $run.Dir 'app-restart.log') -Force
}

# --- the tip of a fresh profile -------------------------------------------------------

# The presentation editor of a fresh profile shows "New: GIF playback in
# slideshow mode" over the slide, and the tip takes the Ctrl+S that follows.
# Its button is pressed through the page, whatever its label is in the
# language of the editor. Nothing is done without the channel.
function Close-FeatureTip($run) {
    if (-not (Test-PageChannel)) { return }
    try {
        $answer = Invoke-PageFunction $run 'close-tip.js'
    } catch {
        Add-Note $run ('tip: ' + $_.Exception.Message)
        return
    }
    if ($answer -ceq 'OK tips=0') { return }
    Add-Note $run ('tip: ' + $answer)
}
