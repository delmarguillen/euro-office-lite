"""Send one Ctrl+S to the verified editor on the Harness Xvfb display."""
import ctypes as c
import sys


def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.argtypes = args
    fn.restype = result
    return fn


def save(pid, window):
    x11 = c.CDLL('libX11.so.6')
    xdo = c.CDLL('libxdo.so.3')
    ptr, xid = c.c_void_p, c.c_ulong
    open_display = bind(x11, 'XOpenDisplay', ptr, c.c_char_p)
    close = bind(x11, 'XCloseDisplay', c.c_int, ptr)
    grab = bind(x11, 'XGrabServer', c.c_int, ptr)
    ungrab = bind(x11, 'XUngrabServer', c.c_int, ptr)
    create = bind(xdo, 'xdo_new_with_opened_display', ptr, ptr, c.c_char_p, c.c_int)
    free = bind(xdo, 'xdo_free', None, ptr)
    owner = bind(xdo, 'xdo_get_pid_window', c.c_int, ptr, xid)
    active = bind(xdo, 'xdo_get_active_window', c.c_int, ptr, c.POINTER(xid))
    # GTK focuses an internal child. Compare its enclosing client window.
    focus = bind(xdo, 'xdo_get_focused_window_sane', c.c_int, ptr, c.POINTER(xid))
    send = bind(xdo, 'xdo_send_keysequence_window', c.c_int, ptr, xid, c.c_char_p, c.c_uint)
    display = open_display(None)
    if not display:
        return 1
    try:
        handle = create(display, None, 0)
        if not handle:
            return 1
        current = xid()
        # Keep the final checks and XTEST dispatch on one connection. Sending
        # directly to a nonzero XID uses XSendEvent, ignored by WebKitGTK.
        grab(display)
        try:
            if owner(handle, window) != pid:
                return 3
            for query in (active, focus):
                if query(handle, c.byref(current)) or current.value != window:
                    return 3
            return 1 if send(handle, 0, b'ctrl+s', 12000) else 0
        finally:
            ungrab(display)
            free(handle)
    finally:
        close(display)


if __name__ == '__main__':
    sys.exit(save(int(sys.argv[1]), int(sys.argv[2])))
