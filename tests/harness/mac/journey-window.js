// Return only the unique visible editor window owned by the given process.
// CGWindow numbers, unlike AX titles or display rectangles, work with screencapture -l.
ObjC.import('CoreGraphics');

function run(argv) {
    var windows = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo(17, 0)));
    var owned = windows.filter(function (w) {
        return w.kCGWindowOwnerPID === Number(argv[0]) && w.kCGWindowLayer === 0 &&
               w.kCGWindowAlpha > 0 && w.kCGWindowBounds.Width >= 640 && w.kCGWindowBounds.Height >= 400;
    });
    if (owned.length !== 1) throw new Error('expected one visible editor window');
    var box = owned[0].kCGWindowBounds;
    if (argv[1] === 'title') {
        // The toolbars and slide strip are fixed in points. Center the real title
        // for both the 1024x684 and 1280x800 editor windows.
        return Math.round(box.X + box.Width / 2 + 122) + ' ' + Math.round(box.Y + box.Height / 2 + 44);
    }
    return String(owned[0].kCGWindowNumber);
}
