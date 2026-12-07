-- save-name.applescript PID NAME: writes NAME into the name field of the save
-- panel, the sheet of the standard window of PID, and answers the name the
-- field then holds. Keys do not do it: after Go to Folder, Cmd+A does not
-- reach the field, which takes the typed text over the name without its
-- extension, and "exported.pdf" becomes "exported.pdf.docx".
-- The name field is the first text field of the sheet that holds a name: the
-- Tags field next to it starts empty. The process is named by its pid in
-- every query, as in windows.applescript.
on run argv
	set targetPid to (item 1 of argv) as integer
	set newName to item 2 of argv
	tell application "System Events"
		tell sheet 1 of (first window of (first application process whose unix id is targetPid) whose subrole is "AXStandardWindow")
			set fieldCount to count text fields
			if fieldCount is 0 then error "the save panel has no text field" number 1
			set target to 1
			repeat with k from 1 to fieldCount
				set fieldValue to value of text field k
				if fieldValue is not missing value and fieldValue is not "" then
					set target to k
					exit repeat
				end if
			end repeat
			set focused of text field target to true
			set value of text field target to newName
			return value of text field target
		end tell
	end tell
end run
