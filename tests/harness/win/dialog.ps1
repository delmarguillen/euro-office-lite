# dialog.ps1: the file name of the native Open and Save As dialogs, typed
# with window messages to its box and not with keys, so a window that takes the
# foreground meanwhile does not get it. Dot-sourced by run.ps1, never run on
# its own. Kept in ASCII, like lib.ps1.

$FileDialogSource = @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class EolFileDialog
{
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string className, string title);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr wParam, string lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr wParam, StringBuilder lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")]
    static extern int GetDlgCtrlID(IntPtr window);

    // Every window under PARENT, depth first, in the order of their Z order.
    public static IntPtr[] Descendants(IntPtr parent)
    {
        List<IntPtr> found = new List<IntPtr>();
        Walk(parent, found);
        return found.ToArray();
    }

    static void Walk(IntPtr parent, List<IntPtr> found)
    {
        IntPtr child = FindWindowEx(parent, IntPtr.Zero, null, null);
        while (child != IntPtr.Zero && found.Count < 5000)
        {
            found.Add(child);
            Walk(child, found);
            child = FindWindowEx(parent, child, null, null);
        }
    }

    public static int IdOf(IntPtr window)
    {
        return GetDlgCtrlID(window);
    }

    // EM_SETSEL over all the text, then one WM_CHAR per character: the edit
    // box tells the dialog of each change, which WM_SETTEXT alone does not.
    public static void TypeText(IntPtr window, string text)
    {
        SendMessage(window, 0x00B1, IntPtr.Zero, new IntPtr(-1));
        foreach (char character in text)
        {
            SendMessage(window, 0x0102, new IntPtr(character), IntPtr.Zero);
        }
    }

    // WM_GETTEXT
    public static string TextOf(IntPtr window)
    {
        StringBuilder text = new StringBuilder(1024);
        SendMessage(window, 0x000D, new IntPtr(text.Capacity), text);
        return text.ToString();
    }
}
'@

function Initialize-FileDialogNative {
    if ('EolFileDialog' -as [type]) { return }
    Add-Type -TypeDefinition $FileDialogSource
}

# The default button of the dialog, Save or Open, is IDOK whatever its label.
$DefaultButtonId = 1

# The file name box: the first visible Edit of the dialog. The address bar
# has its Edit only while its path is being edited.
function Find-FileNameEdit([IntPtr]$dialog) {
    foreach ($window in [EolFileDialog]::Descendants($dialog)) {
        if ([EolNative]::ClassOf($window) -ne 'Edit') { continue }
        if (-not [EolNative]::IsWindowVisible($window)) { continue }
        return $window
    }
    return [IntPtr]::Zero
}

# Types PATH into the file name box of DIALOG with window messages and sends
# it the command of its default button, as a click on it does. Returns what
# it did, or why not.
function Submit-FileDialog([IntPtr]$dialog, [string]$path) {
    Initialize-FileDialogNative
    $edit = Find-FileNameEdit $dialog
    if ($edit -eq [IntPtr]::Zero) { return 'no visible Edit' }
    $button = [EolNative]::GetDlgItem($dialog, $DefaultButtonId)
    if ($button -eq [IntPtr]::Zero) { return 'no default button' }
    [EolFileDialog]::TypeText($edit, $path)
    $set = [EolFileDialog]::TextOf($edit)
    if ($set -ne $path) { return ('the Edit (id {0}) holds {1}' -f [EolFileDialog]::IdOf($edit), $set) }
    # WM_COMMAND with IDOK and BN_CLICKED: no activation needed, unlike BM_CLICK.
    [void][EolNative]::PostMessage($dialog, 0x0111, [IntPtr]$DefaultButtonId, $button)
    return ('set: Edit id {0}' -f [EolFileDialog]::IdOf($edit))
}

# Gives PATH to the file dialog of the case: with window messages, or, when
# that fails, typed into the dialog in the foreground. False when neither
# could be done.
function Complete-FileDialog($run, [IntPtr]$dialog, [string]$path) {
    Start-Sleep -Seconds 1
    $how = ''
    try {
        $how = Submit-FileDialog $dialog $path
    } catch {
        $how = $_.Exception.Message
    }
    if ($how.StartsWith('set:')) {
        Add-Note $run ('file name ' + $how)
        if (Wait-Until 10 { -not (Test-Dialog $run.ProcessId) }) { return $true }
        $how = 'the dialog stayed open'
    }
    Add-Note $run ('file name typed: ' + $how)
    if (-not (Set-Foreground $dialog)) { return $false }
    # The dialog offers the name of the document, selected or not: replace it.
    Send-Keys 'ctrl+a'
    Send-Text $path
    Send-Keys 'Return'
    return $true
}
