# dialog.ps1: the file name of the native Open and Save As dialogs, given
# through UI Automation and not with keys, so a window that takes the
# foreground meanwhile does not get it. Dot-sourced by run.ps1, never run on
# its own. Kept in ASCII, like lib.ps1.

# The file name box is AutomationId 1001 in a Save As dialog and 1148 in an
# Open dialog; the default button, Save or Open, is 1. The ids do not depend
# on the language of the system.
$FileNameBoxIds = @('1001', '1148')
$DefaultButtonId = '1'

function Import-Automation {
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
}

# The first element under ROOT with that AutomationId and one of the control
# types, or $null.
function Find-AutomationElement($root, [string]$automationId, $controlTypes) {
    $element = [System.Windows.Automation.AutomationElement]
    $byId = New-Object System.Windows.Automation.PropertyCondition($element::AutomationIdProperty, $automationId)
    foreach ($controlType in $controlTypes) {
        $byType = New-Object System.Windows.Automation.PropertyCondition($element::ControlTypeProperty, $controlType)
        $both = New-Object System.Windows.Automation.AndCondition($byId, $byType)
        $found = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $both)
        if ($found) { return $found }
    }
    return $null
}

function Find-FileNameBox($root) {
    $edit = @([System.Windows.Automation.ControlType]::Edit)
    foreach ($id in $FileNameBoxIds) {
        $box = Find-AutomationElement $root $id $edit
        if ($box) { return $box }
    }
    return $null
}

# Sets PATH as the file name of DIALOG and presses its default button. False
# when the dialog does not have both.
function Submit-FileDialog([IntPtr]$dialog, [string]$path) {
    Import-Automation
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($dialog)
    $box = Find-FileNameBox $root
    if (-not $box) { return $false }
    $buttons = @([System.Windows.Automation.ControlType]::Button, [System.Windows.Automation.ControlType]::SplitButton)
    $button = Find-AutomationElement $root $DefaultButtonId $buttons
    if (-not $button) { return $false }
    $box.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($path)
    $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    return $true
}

# Gives PATH to the file dialog of the case: through UI Automation, or, when
# that fails, typed into the dialog in the foreground. False when neither
# could be done.
function Complete-FileDialog($run, [IntPtr]$dialog, [string]$path) {
    Start-Sleep -Seconds 1
    try {
        if (Submit-FileDialog $dialog $path) {
            Add-Note $run 'file name through UI Automation'
            return $true
        }
        Add-Note $run 'file name typed: the dialog has no file name box or default button'
    } catch {
        Add-Note $run ('file name typed: ' + $_.Exception.Message)
    }
    if (-not (Set-Foreground $dialog)) { return $false }
    # The dialog offers the name of the document, selected or not: replace it.
    Send-Keys 'ctrl+a'
    Send-Text $path
    Send-Keys 'Return'
    return $true
}
