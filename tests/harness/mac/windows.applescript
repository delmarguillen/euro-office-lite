-- windows.applescript PID: one "SUBROLE<tab>TEXT" line per window of the
-- process PID, and one "AXSheet<tab>TEXT" line per sheet of that window.
-- TEXT is the name of the window. A dialog, a sheet, an alert or a file panel
-- often has none: for a window that is not a standard one and for a sheet,
-- TEXT also has the texts of the elements inside it (the values of its static
-- texts, the names of its buttons), joined by " / ". A value System Events
-- does not have is left out, never written as "missing value".
--
-- System Events gives back a process by its name, and two processes of the
-- app share it: a reference it returned would reach the first one. So every
-- query names the process by its pid again, and keeps no reference.
on run argv
	set targetPid to (item 1 of argv) as integer
	set out to ""
	tell application "System Events"
		if not (exists (first application process whose unix id is targetPid)) then return ""
		set windowCount to count windows of (first application process whose unix id is targetPid)
	end tell
	repeat with i from 1 to windowCount
		set out to out & my describeWindow(targetPid, i)
	end repeat
	if out contains "roles: none" then set out to out & my otherWindows(targetPid)
	return out
end run

-- A sheet with no element inside may stand for an alert the app runs as a
-- window of its own that is not among its windows: the windows among the
-- elements of the process that are not standard ones, with their texts.
on otherWindows(targetPid)
	set out to ""
	tell application "System Events"
		set elementCount to count UI elements of (first application process whose unix id is targetPid)
	end tell
	repeat with k from 1 to elementCount
		set elementRole to ""
		set elementSubrole to ""
		set found to {}
		tell application "System Events"
			tell UI element k of (first application process whose unix id is targetPid)
				try
					set elementRole to my textOf(role)
					set elementSubrole to my textOf(subrole)
				end try
				if elementRole is "AXWindow" and elementSubrole is not "AXStandardWindow" then
					try
						set found to my nonEmpty({name})
					end try
					set found to found & my contentTexts(it)
				end if
			end tell
		end tell
		if found is not {} then set out to out & "AXOtherWindow" & tab & my joined(found) & linefeed
	end repeat
	return out
end otherWindows

-- The line of window I and the lines of its sheets.
on describeWindow(targetPid, i)
	set windowRole to ""
	set found to {}
	set sheetCount to 0
	tell application "System Events"
		tell window i of (first application process whose unix id is targetPid)
			try
				set windowRole to my textOf(subrole)
			end try
			try
				set found to my nonEmpty({name})
			end try
			if windowRole is not "AXStandardWindow" then set found to found & my dialogTexts(targetPid, it)
			try
				set sheetCount to count sheets
			end try
		end tell
	end tell
	set out to windowRole & tab & my joined(found) & linefeed
	repeat with j from 1 to sheetCount
		set out to out & my describeSheet(targetPid, i, j)
	end repeat
	return out
end describeWindow

on describeSheet(targetPid, i, j)
	set found to {}
	tell application "System Events"
		tell sheet j of window i of (first application process whose unix id is targetPid)
			try
				set found to my nonEmpty({name})
			end try
			set found to found & my dialogTexts(targetPid, it)
		end tell
	end tell
	return "AXSheet" & tab & my joined(found) & linefeed
end describeSheet

-- The texts of a dialog or sheet. A process that is not in front may give
-- none for the elements of its sheet: it is brought to the front once and
-- read again. Still without text, the roles of the elements inside stand for
-- it, so the detail of a case says what the dialog holds.
on dialogTexts(targetPid, element)
	set found to my contentTexts(element)
	if found is not {} then return found
	tell application "System Events"
		try
			set frontmost of (first application process whose unix id is targetPid) to true
		end try
	end tell
	delay 0.5
	set found to my contentTexts(element)
	if found is not {} then return found
	return {"roles: " & my roleList(element)}
end dialogTexts

-- The roles of the elements inside the element, two levels down, in one text.
on roleList(element)
	set found to {}
	tell application "System Events"
		try
			set found to found & my textsOf(role of every UI element of element)
		end try
		try
			set found to found & my textsOf(role of every UI element of every UI element of element)
		end try
	end tell
	set saved to AppleScript's text item delimiters
	set AppleScript's text item delimiters to " "
	set oneLine to found as text
	set AppleScript's text item delimiters to saved
	if oneLine is "" then return "none"
	return oneLine
end roleList

-- The values and the names of the elements inside the element, four levels
-- down, whatever their class: the message of an alert, the labels and buttons
-- of a file panel. An alert puts them under elements that are not groups.
-- Each query starts from the specifier of the element, so it still names the
-- process by its pid.
on contentTexts(element)
	set found to {}
	tell application "System Events"
		try
			set found to found & my textsOf(value of every UI element of element)
		end try
		try
			set found to found & my textsOf(name of every UI element of element)
		end try
		try
			set found to found & my textsOf(value of every UI element of every UI element of element)
		end try
		try
			set found to found & my textsOf(name of every UI element of every UI element of element)
		end try
		try
			set found to found & my textsOf(value of every UI element of every UI element of every UI element of element)
		end try
		try
			set found to found & my textsOf(name of every UI element of every UI element of every UI element of element)
		end try
		try
			set found to found & my textsOf(value of every UI element of every UI element of every UI element of every UI element of element)
		end try
		try
			set found to found & my textsOf(name of every UI element of every UI element of every UI element of every UI element of element)
		end try
	end tell
	return my withoutRepeats(found)
end contentTexts

-- The texts of a list of lists, flat: a number or a flag (the value of a
-- check box) is not text.
on textsOf(values)
	set kept to {}
	repeat with v in my flattened(values)
		set t to contents of v
		if class of t is text and t is not "" then set end of kept to t
	end repeat
	return kept
end textsOf

-- The texts in their order, each once: a button gives the same text as its
-- value and as its name.
on withoutRepeats(pieces)
	set kept to {}
	repeat with t in pieces
		if kept does not contain {contents of t} then set end of kept to contents of t
	end repeat
	return kept
end withoutRepeats

-- A list of lists, at any depth, as one list.
on flattened(values)
	if class of values is not list then return {values}
	set flat to {}
	repeat with v in values
		set flat to flat & my flattened(contents of v)
	end repeat
	return flat
end flattened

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
