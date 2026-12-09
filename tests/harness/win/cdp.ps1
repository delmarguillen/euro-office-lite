# cdp.ps1: the debugging channel of WebView2 (Chrome DevTools Protocol) for
# the Windows harness. Dot-sourced by run.ps1, never run on its own. Kept in
# ASCII, like lib.ps1.
#
# The app is started with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS, which WebView2
# appends to the arguments the app gives its browser process: the page then
# answers the protocol on a port of the loopback interface. The app needs no
# change for it. Only System.Net of .NET is used, so the harness still needs
# nothing but PowerShell on the machine.

# The state of the channel: whether run.ps1 opened it, whether it was found
# not to work, and the connection to the page of one app.
$Cdp = @{
    Enabled = $false
    Broken = $false
    Seen = $false
    Socket = $null
    ProcessId = 0
    NextId = 0
}

# Seconds a connection waits for the page to be listed, for an answer, and
# for a second page of the same browser to go.
$CdpPageSeconds = 30
$CdpAnswerSeconds = 30
$CdpSinglePageSeconds = 10

# The port: HARNESS_CDP_PORT, or 9222. The same for every case: the browser
# process of WebView2 can outlive its app for a moment, and an app started on
# the same data folder with other arguments would fail to create its view.
function Get-CdpPort {
    if ($env:HARNESS_CDP_PORT) { return [int]$env:HARNESS_CDP_PORT }
    return 9222
}

# Chromium listens on 127.0.0.1 unless told otherwise.
function Get-CdpBrowserArguments {
    return ('--remote-debugging-port={0}' -f (Get-CdpPort))
}

# Every app run.ps1 starts from now on inherits the variable.
function Enable-CdpForApps {
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = Get-CdpBrowserArguments
    $Cdp.Enabled = $true
    $Cdp.Broken = $false
    Write-Log ('debugging channel: WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=' + $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS)
}

function Test-PageChannel {
    return ($Cdp.Enabled -and -not $Cdp.Broken)
}

# The browser processes of WebView2 with the data folder of the app. One can
# outlive its app for a moment and keep files of that folder open.
function Get-OwnBrowserProcesses {
    $all = @(Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe'")
    return @($all | Where-Object { ([string]$_.CommandLine).Contains($AppIdentifier) })
}

# Waits for those processes to end, and ends any still there after 20 s.
function Wait-OwnBrowserGone {
    if (Wait-Until 20 { @(Get-OwnBrowserProcesses).Count -eq 0 }) { return }
    foreach ($process in @(Get-OwnBrowserProcesses)) {
        Write-Log ('a browser process of WebView2 stays after its app, ending it: pid ' + $process.ProcessId)
        Stop-Process -Id $process.ProcessId -Force -ErrorAction SilentlyContinue
    }
}

# --- HTTP: the list of targets --------------------------------------------------

# The text of http://127.0.0.1:PORT/PATH, or nothing when nothing answers.
function Get-CdpHttpText([string]$path) {
    $url = 'http://127.0.0.1:{0}/{1}' -f (Get-CdpPort), $path
    $request = [System.Net.HttpWebRequest]::Create($url)
    $request.Proxy = $null
    $request.Timeout = 2000
    try {
        $response = $request.GetResponse()
    } catch {
        return ''
    }
    try {
        $reader = New-Object System.IO.StreamReader($response.GetResponseStream(), [System.Text.Encoding]::UTF8)
        return $reader.ReadToEnd()
    } finally {
        $response.Close()
    }
}

# The pages the browser lists, each with its webSocketDebuggerUrl.
function Get-CdpPages {
    $text = Get-CdpHttpText 'json/list'
    if (-not $text) { return @() }
    try {
        $targets = ConvertFrom-Json $text
    } catch {
        return @()
    }
    return @($targets | Where-Object { $_.type -eq 'page' -and $_.webSocketDebuggerUrl })
}

# The page of the app. Two apps on the same data folder share one browser,
# and the page of an app that just ended can stay listed for a moment: one
# page is waited for, and the first is taken when two stay.
function Wait-CdpPage {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    while ($watch.Elapsed.TotalSeconds -lt $CdpPageSeconds) {
        $pages = @(Get-CdpPages)
        if ($pages.Count -eq 1) { return $pages[0] }
        if ($pages.Count -gt 1 -and $watch.Elapsed.TotalSeconds -ge $CdpSinglePageSeconds) {
            Write-Log ('debugging channel: {0} pages listed, taking the first' -f $pages.Count)
            return $pages[0]
        }
        Start-Sleep -Milliseconds 500
    }
    return $null
}

# --- WebSocket: commands --------------------------------------------------------

function Close-Cdp {
    $socket = $Cdp.Socket
    $Cdp.Socket = $null
    $Cdp.ProcessId = 0
    if (-not $socket) { return }
    try { $socket.Abort() } catch { }
    $socket.Dispose()
}

# Connects to the page of the app of PROCESSID, unless already connected.
# When no page has shown in this run, the channel is marked broken, so later
# cases do not wait for it again.
function Connect-Cdp([int]$processId) {
    if (-not (Test-PageChannel)) { throw 'the debugging channel is not open' }
    $socket = $Cdp.Socket
    $open = [System.Net.WebSockets.WebSocketState]::Open
    if ($socket -and $Cdp.ProcessId -eq $processId -and $socket.State -eq $open) { return }
    Close-Cdp
    $page = Wait-CdpPage
    if (-not $page) {
        if (-not $Cdp.Seen) { $Cdp.Broken = $true }
        throw ('nothing answers on port {0}: the page is not listed' -f (Get-CdpPort))
    }
    $Cdp.Seen = $true
    $socket = New-Object System.Net.WebSockets.ClientWebSocket
    $socket.Options.Proxy = $null
    $connected = $socket.ConnectAsync([Uri]$page.webSocketDebuggerUrl, [System.Threading.CancellationToken]::None).Wait(5000)
    if (-not $connected) {
        $socket.Abort()
        throw ('no connection to ' + $page.webSocketDebuggerUrl)
    }
    $Cdp.Socket = $socket
    $Cdp.ProcessId = $processId
    $Cdp.NextId = 0
}

function Send-CdpMessage([string]$text) {
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($text)
    $segment = [System.ArraySegment[byte]]::new($bytes)
    $type = [System.Net.WebSockets.WebSocketMessageType]::Text
    $sent = $Cdp.Socket.SendAsync($segment, $type, $true, [System.Threading.CancellationToken]::None).Wait(5000)
    if (-not $sent) { throw 'the page did not take the command' }
}

# One whole message, which can come in several frames.
function Receive-CdpMessage([int]$timeoutMs) {
    $buffer = New-Object byte[] 65536
    $stream = New-Object System.IO.MemoryStream
    try {
        do {
            $segment = [System.ArraySegment[byte]]::new($buffer)
            $task = $Cdp.Socket.ReceiveAsync($segment, [System.Threading.CancellationToken]::None)
            if (-not $task.Wait($timeoutMs)) { throw 'the page did not answer in time' }
            $received = $task.Result
            if ($received.MessageType -eq [System.Net.WebSockets.WebSocketMessageType]::Close) { throw 'the page closed the connection' }
            $stream.Write($buffer, 0, $received.Count)
        } while (-not $received.EndOfMessage)
        return [System.Text.Encoding]::UTF8.GetString($stream.ToArray())
    } finally {
        $stream.Dispose()
    }
}

function Test-HasProperty($object, [string]$name) {
    return ($null -ne $object.PSObject.Properties[$name])
}

# Sends METHOD with PARAMS and returns the result of its answer. Events that
# arrive in between are skipped. A connection that failed is closed.
function Invoke-Cdp([string]$method, $params) {
    if ($null -eq $params) { $params = @{} }
    $Cdp.NextId++
    $id = $Cdp.NextId
    $command = @{ id = $id; method = $method; params = $params }
    try {
        Send-CdpMessage (ConvertTo-Json $command -Compress -Depth 6)
        $watch = [System.Diagnostics.Stopwatch]::StartNew()
        while ($watch.Elapsed.TotalSeconds -lt $CdpAnswerSeconds) {
            $message = ConvertFrom-Json (Receive-CdpMessage ($CdpAnswerSeconds * 1000))
            if (-not (Test-HasProperty $message 'id')) { continue }
            if ($message.id -ne $id) { continue }
            if (Test-HasProperty $message 'error') { throw ($method + ': ' + $message.error.message) }
            return $message.result
        }
    } catch {
        Close-Cdp
        throw
    }
    Close-Cdp
    throw ($method + ': no answer in time')
}

# The value of EXPRESSION in the page, as text. A thrown error becomes one
# here, with its description.
function Invoke-CdpEvaluate([string]$expression) {
    $result = Invoke-Cdp 'Runtime.evaluate' @{ expression = $expression; returnByValue = $true }
    if (Test-HasProperty $result 'exceptionDetails') {
        $description = $result.exceptionDetails.text
        if (Test-HasProperty $result.exceptionDetails 'exception') { $description = $result.exceptionDetails.exception.description }
        throw ('the page threw: ' + $description)
    }
    $value = $result.result
    if (-not (Test-HasProperty $value 'value')) { return [string]$value.type }
    return [string]$value.value
}

# What run.ps1 asks the page: the value of an expression in the page of the
# app of the case.
function Invoke-PageScript($run, [string]$expression) {
    Connect-Cdp $run.ProcessId
    return (Invoke-CdpEvaluate $expression)
}

# --- input through the page: mouse and keys of the Input domain ----------------
# These events go to the renderer of the page, not to the input queue of the
# system, so they do not need the window in the foreground.

# HARNESS_PAGE_INPUT=cdp types through the page while the channel works;
# anything else, or a channel found broken, through keys sent to the
# foreground window (keybd_event).
function Get-PageInput {
    if ($env:HARNESS_PAGE_INPUT -ne 'cdp') { return 'keys' }
    if (-not (Test-PageChannel)) { return 'keys' }
    return 'cdp'
}

# The modifiers of the Input domain: Alt 1, Ctrl 2, Meta 4, Shift 8.
$CdpModifierBits = @{ alt = 1; ctrl = 2; super = 4; shift = 8 }

# What the Input domain needs for a key name of the case files: key, code
# and the Windows virtual-key code.
$CdpKeys = @{
    ctrl = @('Control', 'ControlLeft', 0x11)
    alt = @('Alt', 'AltLeft', 0x12)
    shift = @('Shift', 'ShiftLeft', 0x10)
    super = @('Meta', 'MetaLeft', 0x5B)
    BackSpace = @('Backspace', 'Backspace', 0x08)
    Tab = @('Tab', 'Tab', 0x09)
    Return = @('Enter', 'Enter', 0x0D)
    Escape = @('Escape', 'Escape', 0x1B)
    space = @(' ', 'Space', 0x20)
    Prior = @('PageUp', 'PageUp', 0x21)
    Page_Up = @('PageUp', 'PageUp', 0x21)
    Next = @('PageDown', 'PageDown', 0x22)
    Page_Down = @('PageDown', 'PageDown', 0x22)
    End = @('End', 'End', 0x23)
    Home = @('Home', 'Home', 0x24)
    Left = @('ArrowLeft', 'ArrowLeft', 0x25)
    Up = @('ArrowUp', 'ArrowUp', 0x26)
    Right = @('ArrowRight', 'ArrowRight', 0x27)
    Down = @('ArrowDown', 'ArrowDown', 0x28)
    Insert = @('Insert', 'Insert', 0x2D)
    Delete = @('Delete', 'Delete', 0x2E)
}
foreach ($number in 1..12) { $CdpKeys['F' + $number] = @(('F' + $number), ('F' + $number), (0x6F + $number)) }

# Key, code and virtual-key code of a key name; a single letter or digit is
# its own key.
function Get-CdpKey([string]$name) {
    if ($CdpKeys.ContainsKey($name)) { return $CdpKeys[$name] }
    if ($name -cmatch '^[A-Za-z]$') { return @($name.ToLowerInvariant(), ('Key' + $name.ToUpperInvariant()), [int][char]$name.ToUpperInvariant()) }
    if ($name -cmatch '^[0-9]$') { return @($name, ('Digit' + $name), [int][char]$name) }
    throw ('unknown key name: ' + $name)
}

function Send-CdpKeyEvent([string]$type, $key, [int]$modifiers, [string]$text) {
    $params = @{ type = $type; key = $key[0]; code = $key[1]; windowsVirtualKeyCode = $key[2]; nativeVirtualKeyCode = $key[2]; modifiers = $modifiers }
    if ($text) {
        $params['text'] = $text
        $params['unmodifiedText'] = $text
    }
    [void](Invoke-Cdp 'Input.dispatchKeyEvent' $params)
}

# One chord, 'ctrl+End' or 'shift': the modifiers go down in order, the key
# is pressed, and they go up in reverse. Returns the keydown events sent.
function Send-CdpChord([string]$chord) {
    $names = @($chord.Split('+'))
    $modifiers = 0
    $down = @()
    $sent = 0
    for ($position = 0; $position -lt $names.Count; $position++) {
        $name = $names[$position]
        $key = Get-CdpKey $name
        $isLast = ($position -eq $names.Count - 1)
        if ($CdpModifierBits.ContainsKey($name) -and -not $isLast) {
            $modifiers = $modifiers -bor $CdpModifierBits[$name]
            Send-CdpKeyEvent 'rawKeyDown' $key $modifiers ''
            $down += ,$key
            $sent++
            continue
        }
        # Space, a letter or a digit typed with no Ctrl or Alt writes itself.
        $text = ''
        $writes = ($name -cmatch '^[A-Za-z0-9]$' -or $name -ceq 'space') -and (($modifiers -band 3) -eq 0)
        if ($writes) {
            $text = $key[0]
            if (($modifiers -band 8) -and $name -cmatch '^[a-z]$') { $text = $name.ToUpperInvariant() }
            Send-CdpKeyEvent 'keyDown' $key $modifiers $text
        } else {
            Send-CdpKeyEvent 'rawKeyDown' $key $modifiers ''
        }
        $sent++
        Send-CdpKeyEvent 'keyUp' $key $modifiers ''
    }
    for ($index = $down.Count - 1; $index -ge 0; $index--) {
        $modifiers = $modifiers -band (-bnot $CdpModifierBits[$names[$index]])
        Send-CdpKeyEvent 'keyUp' $down[$index] $modifiers ''
    }
    return $sent
}

# A character of printable ASCII is typed as its key; any other is inserted
# as text, as an input method would.
function Send-CdpCharacter([char]$character) {
    $code = [int]$character
    if ($code -lt 0x20 -or $code -gt 0x7E) {
        [void](Invoke-Cdp 'Input.insertText' @{ text = [string]$character })
        return 0
    }
    $text = [string]$character
    $virtual = 0
    if ($text -cmatch '^[A-Za-z0-9 ]$') { $virtual = [int][char]$text.ToUpperInvariant() }
    $key = @($text, '', $virtual)
    Send-CdpKeyEvent 'keyDown' $key 0 $text
    Send-CdpKeyEvent 'keyUp' $key 0 ''
    return 1
}

# A click of the left button at a point of the page, in CSS pixels.
function Send-CdpClick([double]$x, [double]$y) {
    foreach ($type in 'mouseMoved', 'mousePressed', 'mouseReleased') {
        $params = @{ type = $type; x = $x; y = $y; button = 'left'; clickCount = 1 }
        if ($type -eq 'mouseMoved') { $params['button'] = 'none'; $params['clickCount'] = 0 }
        [void](Invoke-Cdp 'Input.dispatchMouseEvent' $params)
    }
}
