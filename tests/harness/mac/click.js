// click.js X Y [PID [canvas]]: a left click at the point X Y of the screen, in
// the coordinates center.applescript prints. Run with osascript -l JavaScript.
//
// The pointer moves there, then the button goes down and up, as events of the
// mouse itself (Quartz events posted at the HID tap), like xdotool on Linux
// and mouse_event on Windows. The "click at" of System Events is not that: it
// looks for the UI element at the point and sends it a click, which presses a
// button of a page but does nothing on the canvas of an editor.
//
// osascript needs the Accessibility permission to post the events.
ObjC.import('CoreGraphics');

// CGEventType
var MOUSE_MOVED = 5;
var LEFT_MOUSE_DOWN = 1;
var LEFT_MOUSE_UP = 2;
// kCGMouseButtonLeft
var LEFT_BUTTON = 0;
// kCGHIDEventTap
var HID_TAP = 0;

function post(type, point, target) {
	var event = $.CGEventCreateMouseEvent(null, type, point, LEFT_BUTTON);
	if (target) $.CGEventPostToPid(target, event);
	else $.CGEventPost(HID_TAP, event);
}

// Quartz lists noninteractive screen overlays above the slide. Check the
// actual accessibility hit target as well as the frontmost app and window.
function checkOwner(point, pid, canvas) {
	ObjC.import('AppKit');
	if ($.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier !== pid) {
		throw new Error('click point not owned by frontmost editor');
	}
	if (canvas) checkHitTarget(point, pid);
	checkWindow(point, pid);
}

function checkHitTarget(point, pid) {
	ObjC.import('ApplicationServices');
	var element = Ref(), owner = Ref();
	if ($.AXUIElementCopyElementAtPosition($.AXUIElementCreateSystemWide(), point.x, point.y, element) !== 0 ||
		$.AXUIElementGetPid(element[0], owner) !== 0 || owner[0] !== pid) {
		throw new Error('click point not owned by editor');
	}
}

function checkWindow(point, pid) {
	var windows = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo(17, 0)));
	for (var i = 0; i < windows.length; i++) {
		var w = windows[i], box = w.kCGWindowBounds;
		if (w.kCGWindowLayer !== 0 || w.kCGWindowAlpha === 0 || point.x < box.X || point.x >= box.X + box.Width ||
			point.y < box.Y || point.y >= box.Y + box.Height) continue;
		if (w.kCGWindowOwnerPID === pid) return;
		break;
	}
	throw new Error('click point not owned by editor');
}

function run(argv) {
	var point = { x: Number(argv[0]), y: Number(argv[1]) };
	var canvas = argv.length === 4 && argv[3] === 'canvas';
	if ((argv.length !== 2 && argv.length !== 3 && !canvas) || isNaN(point.x) || isNaN(point.y) ||
		(argv.length >= 3 && !/^[1-9][0-9]*$/.test(argv[2]))) {
		throw new Error('usage: click.js X Y [PID [canvas]]');
	}
	var pid = argv.length >= 3 ? Number(argv[2]) : 0;
	// A process-only event does not put the caret inside the slide title.
	var target = canvas ? 0 : pid;
	if (pid) checkOwner(point, pid, canvas);
	post(MOUSE_MOVED, point, target);
	delay(0.2);
	if (pid) checkOwner(point, pid, canvas);
	post(LEFT_MOUSE_DOWN, point, target);
	delay(0.1);
	post(LEFT_MOUSE_UP, point, target);
	return 'clicked at ' + point.x + ' ' + point.y;
}
