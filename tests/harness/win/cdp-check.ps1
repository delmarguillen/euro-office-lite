# cdp-check.ps1 [-Installer FILE] [-Port N] [-TryPolicy | -PolicyOnly]
#
# Says whether the page of the installed app answers the debugging protocol
# of WebView2 on this machine. It starts the app with no document and with
# WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=N, then prints
# http://127.0.0.1:N/json/version and /json/list, the address the port listens
# on, the command line of the browser process of WebView2 (its data folder and
# its arguments), whether this process is elevated, and the answer of the
# page to Runtime.evaluate. WebView2 ignores the variable in an elevated
# process; -TryPolicy then tries the same arguments as the policy
# AdditionalBrowserArguments of HKLM, and leaves it set when it works.
# -PolicyOnly sets that policy and starts nothing, for a job that found the
# channel answers only with it.
# Exit status: 0 the page answers, on 127.0.0.1 only; 1 it does not;
# 2 the check could not run.
param(
    [string]$Installer,
    [int]$Port = 9222,
    [switch]$TryPolicy,
    [switch]$PolicyOnly
)

$ErrorActionPreference = 'Stop'
# run.ps1 has parameters of its own, and dot-sourcing it sets them here too.
$Check = @{ Installer = $Installer; Port = $Port; TryPolicy = $TryPolicy.IsPresent; PolicyOnly = $PolicyOnly.IsPresent }
. (Join-Path $PSScriptRoot 'run.ps1')
$env:HARNESS_CDP_PORT = [string]$Check.Port

$PolicyKey = 'HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'

function Write-Section([string]$title) {
    [Console]::Out.WriteLine('--- ' + $title)
}

function Write-Text([string]$text) {
    [Console]::Out.WriteLine($text)
}

# Elevated or not, and what UAC is set to: WebView2 reads the variable only
# in a process that is not elevated.
function Write-Elevation {
    Write-Section 'this process'
    $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object System.Security.Principal.WindowsPrincipal($identity)
    $admin = $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
    Write-Text ('user {0}, in the Administrators role: {1}' -f $identity.Name, $admin)
    $level = @(& whoami.exe /groups | Where-Object { $_ -match 'Mandatory Label' })
    Write-Text ('integrity: ' + (($level -join ' ') -replace '\s+', ' '))
    $lua = Get-ItemProperty -Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' -Name EnableLUA -ErrorAction SilentlyContinue
    if ($lua) { Write-Text ('EnableLUA = ' + $lua.EnableLUA) } else { Write-Text 'EnableLUA: not set' }
    Write-Text ('processor: ' + $env:PROCESSOR_ARCHITECTURE)
}

# The version of the WebView2 runtime the machine has.
function Write-RuntimeVersion {
    Write-Section 'WebView2 runtime'
    $client = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    foreach ($path in ('HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\' + $client), ('HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\' + $client), ('HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients\' + $client)) {
        $key = Get-ItemProperty -Path $path -Name pv -ErrorAction SilentlyContinue
        if ($key) { Write-Text ($path + ': ' + $key.pv) }
    }
}

# The browser processes of WebView2: their data folder and the arguments
# that matter here, without the rest of the command line.
function Write-BrowserProcesses {
    Write-Section 'browser processes of WebView2'
    $found = @(Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe'" | Where-Object { $_.CommandLine -notmatch '--type=' })
    if ($found.Count -eq 0) { Write-Text 'none' }
    foreach ($process in $found) {
        $line = [string]$process.CommandLine
        $folder = [regex]::Match($line, '--user-data-dir="?([^"]+?)"?(\s|$)').Groups[1].Value
        $debug = [regex]::Match($line, '--remote-debugging-[a-z]+=\S+').Value
        Write-Text ('pid {0}, parent {1}: user-data-dir {2}; {3}' -f $process.ProcessId, $process.ParentProcessId, $folder, $(if ($debug) { $debug } else { 'no --remote-debugging-port' }))
    }
}

# Every address the port listens on; ok only when each one is loopback.
function Test-ListensOnLoopback {
    Write-Section ('listeners on port ' + $Check.Port)
    $listeners = @(Get-NetTCPConnection -LocalPort $Check.Port -State Listen -ErrorAction SilentlyContinue)
    if ($listeners.Count -eq 0) {
        Write-Text 'none'
        return $false
    }
    $loopback = $true
    foreach ($listener in $listeners) {
        Write-Text ('{0}:{1}, pid {2}' -f $listener.LocalAddress, $listener.LocalPort, $listener.OwningProcess)
        if ($listener.LocalAddress -ne '127.0.0.1' -and $listener.LocalAddress -ne '::1') { $loopback = $false }
    }
    return $loopback
}

# Starts the app with no document and says whether its page answers.
function Test-Channel([string]$how) {
    Write-Section ('try: ' + $how)
    $exe = Get-AppExe
    $folder = Join-Path ([System.IO.Path]::GetTempPath()) 'eol-cdp-check'
    New-Item -ItemType Directory -Force -Path $folder | Out-Null
    $processId = Start-AppEmpty $exe $folder
    $answers = $false
    try {
        if (-not (Wait-Until 60 { Test-MainWindow $processId })) {
            Write-Text 'the app got no window in 60 s'
            return $false
        }
        $listed = Wait-Until 30 { (Get-CdpHttpText 'json/version') -ne '' }
        Write-BrowserProcesses
        if (-not $listed) {
            Write-Text ('nothing answers http://127.0.0.1:{0}/json/version in 30 s' -f $Check.Port)
            return $false
        }
        Write-Section '/json/version'
        Write-Text (Get-CdpHttpText 'json/version')
        Write-Section '/json/list'
        Write-Text (Get-CdpHttpText 'json/list')
        $loopback = Test-ListensOnLoopback
        Write-Section 'Runtime.evaluate'
        $run = New-Run 'cdp-check'
        $run.ProcessId = $processId
        $Cdp.Enabled = $true
        $Cdp.Broken = $false
        Write-Text (Invoke-PageScript $run 'document.title + " | " + location.href + " | start screen: " + !!document.querySelector("#start-screen")')
        Write-Text ('the page answers; listens only on loopback: ' + $loopback)
        $answers = $loopback
    } catch {
        Write-Text ('error: ' + $_.Exception.Message)
    } finally {
        Close-Cdp
        Write-Text ('app closed: ' + (Close-App $processId))
        # The browser of the app ends a moment after it: the next try must start a new one.
        [void](Wait-Until 15 { @(Get-OwnBrowserProcesses).Count -eq 0 })
    }
    return $answers
}

function Set-Policy([string]$arguments) {
    if (-not (Test-Path -Path $PolicyKey)) { New-Item -Path $PolicyKey -Force | Out-Null }
    Set-ItemProperty -Path $PolicyKey -Name ($AppName + '.exe') -Value $arguments
}

function Remove-Policy {
    Remove-ItemProperty -Path $PolicyKey -Name ($AppName + '.exe') -ErrorAction SilentlyContinue
}

function Invoke-Check {
    if (-not (Test-Windows)) { Stop-Harness 'cdp-check.ps1 starts the Windows app: run it on Windows' }
    if ($Check.PolicyOnly) {
        Set-Policy (Get-CdpBrowserArguments)
        Write-Text ('policy set: ' + $PolicyKey + ' ' + $AppName + '.exe = ' + (Get-CdpBrowserArguments))
        return 0
    }
    Test-MachineFree
    if ($Check.Installer) { Install-App $Check.Installer }
    Test-AppInstalled (Get-AppExe)
    Initialize-Native
    Write-Elevation
    Write-RuntimeVersion
    $arguments = Get-CdpBrowserArguments
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $arguments
    if (Test-Channel ('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=' + $arguments)) {
        Write-Text 'RESULT: the channel answers with the variable'
        return 0
    }
    if (-not $Check.TryPolicy) {
        Write-Text 'RESULT: no channel with the variable'
        return 1
    }
    Remove-Item -Path Env:\WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
    Set-Policy $arguments
    if (Test-Channel ($PolicyKey + ' ' + $AppName + '.exe = ' + $arguments)) {
        Write-Text 'RESULT: no channel with the variable; the channel answers with the policy, which stays set'
        return 0
    }
    Remove-Policy
    Write-Text 'RESULT: no channel with the variable nor with the policy'
    return 1
}

exit (Invoke-Check)
