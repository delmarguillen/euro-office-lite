-- press.applescript PID LABEL [presentation-tip]: clicks the middle of the first element of the
-- standard window of PID whose name, description or value is LABEL (case
-- matters). The search goes level by level, so the shallowest element wins:
-- an HTML button before the text inside it. Fails when there is none.
on run argv
	set targetPid to (item 1 of argv) as integer
	set label to item 2 of argv
	set tipOnly to false
	if (count of argv) > 2 then
		if (item 3 of argv) is not "presentation-tip" or label is not "Got it" then error "unknown button mode"
		set tipOnly to true
	end if
	tell application "System Events"
		set appProcess to first application process whose unix id is targetPid
		set mainWindow to first window of appProcess whose subrole is "AXStandardWindow"
	end tell
	set found to my findLabelled(mainWindow, label, tipOnly)
	if found is missing value then error "nothing named " & label & " in the window" number 1
	tell application "System Events"
		if tipOnly then
			if (unix id of (first application process whose frontmost is true)) is not targetPid then error "lost focus"
			if not my isTipControl(found) then error "tip changed"
		end if
		set {posX, posY} to position of found
		set {elementW, elementH} to size of found
		tell appProcess to click at {posX + elementW div 2, posY + elementH div 2}
	end tell
	return "pressed " & label
end run

-- A web view has thousands of elements: the budget keeps a search for
-- something that is not there to a few seconds.
on findLabelled(root, label, tipOnly)
	set budget to 3000
	set level to {root}
	repeat while level is not {}
		set nextLevel to {}
		repeat with i from 1 to count of level
			set children to my childrenOf(item i of level)
			repeat with j from 1 to count of children
				set child to item j of children
				if my isLabelled(child, label, tipOnly) then return child
				set budget to budget - 1
				if budget is 0 then return missing value
				set end of nextLevel to child
			end repeat
		end repeat
		set level to nextLevel
	end repeat
	return missing value
end findLabelled

on childrenOf(element)
	tell application "System Events"
		try
			return UI elements of element
		end try
	end tell
	return {}
end childrenOf

-- WebKit exposes the label as static text under btn-div. The same tip
-- contains a sibling tip-text group. A matching string alone is ambiguous.
on isTipControl(element)
	tell application "System Events"
		try
			if (role of element) is not "AXStaticText" then return false
			set buttonGroup to value of attribute "AXParent" of element
			if (role of buttonGroup) is not "AXGroup" then return false
			if (value of attribute "AXDOMClassList" of buttonGroup) does not contain "btn-div" then return false
			set containerGroup to value of attribute "AXParent" of buttonGroup
			if (role of containerGroup) is not "AXGroup" then return false
			repeat with sibling in (UI elements of containerGroup)
				if (role of sibling) is "AXGroup" then
					if (value of attribute "AXDOMClassList" of sibling) contains "tip-text" then return true
				end if
			end repeat
		end try
	end tell
	return false
end isTipControl

on isLabelled(element, label, tipOnly)
	set labels to my labelsOf(element)
	considering case
		if not tipOnly then return labels contains {label}
		if labels contains {"Got it"} or labels contains {"Entiendo"} then return my isTipControl(element)
	end considering
	return false
end isLabelled

-- The name, description and value of an element, as text, from one Apple
-- event. A field the element lacks is left out.
on labelsOf(element)
	set found to {}
	tell application "System Events"
		try
			set props to properties of element
		on error
			return my labelsOneByOne(element)
		end try
		try
			set end of found to (name of props) as text
		end try
		try
			set end of found to (description of props) as text
		end try
		try
			set end of found to (value of props) as text
		end try
	end tell
	return found
end labelsOf

-- For an element whose properties cannot be read at once: an Apple event per field.
on labelsOneByOne(element)
	set found to {}
	tell application "System Events"
		try
			set end of found to (name of element) as text
		end try
		try
			set end of found to (description of element) as text
		end try
		try
			set end of found to (value of element) as text
		end try
	end tell
	return found
end labelsOneByOne
