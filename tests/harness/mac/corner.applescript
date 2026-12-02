-- corner.applescript PID: prints "X Y", a point near the top left corner of
-- the first standard window of the process PID, under its title bar, in the
-- coordinates center.applescript uses.
on run argv
	set targetPid to (item 1 of argv) as integer
	tell application "System Events"
		set appProcess to first application process whose unix id is targetPid
		set mainWindow to first window of appProcess whose subrole is "AXStandardWindow"
		set {posX, posY} to position of mainWindow
	end tell
	return ((posX + 40) as text) & " " & ((posY + 120) as text)
end run
