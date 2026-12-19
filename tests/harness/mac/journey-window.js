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
        // The left slide strip and top toolbar offset the slide from the window center.
        return Math.round(box.X + box.Width * 0.60) + ' ' + Math.round(box.Y + box.Height * 0.55);
    }
    return String(owned[0].kCGWindowNumber);
}
