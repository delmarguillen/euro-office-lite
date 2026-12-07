-- windows.applescript PID: one "SUBROLE<tab>TEXT" line per window of the
-- process PID, and one "AXSheet<tab>TEXT" line per sheet of that window.
-- TEXT is the name of the window. A dialog, a sheet, an alert or a file panel
-- often has none: for a window that is not a standard one and for a sheet,
-- TEXT also has the values of its static texts and the names of its buttons,
-- joined by " / ". A value System Events does not have is left out, never
-- written as "missing value".
on run argv
	set targetPid to (item 1 of argv) as integer
	set out to ""
	tell application "System Events"
		set procs to (every application process whose unix id is targetPid)
		if procs is {} then return ""
		set appWindows to windows of (item 1 of procs)
	end tell
	repeat with w in appWindows
		set out to out & my describe(w, "") & linefeed
		repeat with s in my sheetsOf(w)
			set out to out & my describe(s, "AXSheet") & linefeed
		end repeat
	end repeat
	return out
end run

on describe(element, fixedRole)
	set elementRole to fixedRole
	if elementRole is "" then set elementRole to my subroleOf(element)
	set found to my nameOf(element)
	if elementRole is not "AXStandardWindow" then set found to found & my contentTexts(element, 3)
	return elementRole & tab & my joined(found)
end describe

on sheetsOf(element)
	tell application "System Events"
		try
			return sheets of element
		end try
	end tell
	return {}
end sheetsOf

on subroleOf(element)
	tell application "System Events"
		try
			return my textOf(subrole of element)
		end try
	end tell
	return ""
end subroleOf

-- {} or a list with the name of the element.
on nameOf(element)
	tell application "System Events"
		try
			return my nonEmpty({name of element})
		end try
	end tell
	return {}
end nameOf

-- The values of the static texts and the names of the buttons of the element,
-- and of its groups down to DEPTH levels: the message of an alert, the labels
-- and buttons of a file panel.
on contentTexts(element, depth)
	set found to {}
	tell application "System Events"
		try
			set found to found & my nonEmpty(value of every static text of element)
		end try
		try
			set found to found & my nonEmpty(name of every button of element)
		end try
		set innerGroups to {}
		try
			set innerGroups to every group of element
		end try
	end tell
	if depth > 1 then
		repeat with g in innerGroups
			set found to found & my contentTexts(g, depth - 1)
		end repeat
	end if
	return found
end contentTexts

-- The items of a list that are text and not empty, as text.
on nonEmpty(values)
	set kept to {}
	repeat with v in values
		set t to my textOf(contents of v)
		if t is not "" then set end of kept to t
	end repeat
	return kept
end nonEmpty

on textOf(v)
	if v is missing value then return ""
	try
		return v as text
	end try
	return ""
end textOf

-- The pieces in one line: no tab or line break, which would end the field.
on joined(pieces)
	set saved to AppleScript's text item delimiters
	set AppleScript's text item delimiters to " / "
	set oneLine to pieces as text
	set AppleScript's text item delimiters to {tab, return, linefeed}
	set parts to text items of oneLine
	set AppleScript's text item delimiters to " "
	set oneLine to parts as text
	set AppleScript's text item delimiters to saved
	return oneLine
end joined
