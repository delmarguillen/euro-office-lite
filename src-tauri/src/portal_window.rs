// The app window as a portal names it, so that the portal's dialog opens over
// it: "x11:<window id>" on X11 and "wayland:<handle>" on Wayland, where the
// handle is one the compositor gives out for the window on request.
use gtk::glib;
use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::*;
use std::ffi::{c_char, c_void, CStr};
use std::sync::mpsc::Sender;

// Sends the name of `window` once it is known: at once on X11, when the
// compositor answers on Wayland. Sends nothing when the window has no name;
// `sender` is dropped then, which ends the wait for it.
// Call it on the main thread.
pub fn send_name(window: &gtk::ApplicationWindow, sender: Sender<String>) {
    let Some(gdk_window) = window.window() else {
        return;
    };
    if is_wayland(&gdk_window) {
        export_wayland_handle(&gdk_window, sender);
        return;
    }
    if let Ok(x11_window) = gdk_window.downcast::<gdkx11::X11Window>() {
        let _ = sender.send(format!("x11:{:x}", x11_window.xid()));
    }
}

// Gives back the handle a Wayland window was exported with. Nothing to do on
// X11. Call it on the main thread, once the portal's dialog is closed.
pub fn forget_name(window: &gtk::ApplicationWindow) {
    let Some(gdk_window) = window.window() else {
        return;
    };
    if is_wayland(&gdk_window) {
        unsafe { gdk_wayland_sys::gdk_wayland_window_unexport_handle(wayland_window(&gdk_window)) };
    }
}

fn is_wayland(gdk_window: &gtk::gdk::Window) -> bool {
    gdk_window.type_().name() == "GdkWaylandWindow"
}

fn wayland_window(gdk_window: &gtk::gdk::Window) -> *mut gdk_wayland_sys::GdkWaylandWindow {
    let pointer: *mut gtk::gdk::ffi::GdkWindow = gdk_window.to_glib_none().0;
    pointer.cast()
}

// GDK asks the compositor (xdg-foreign) for a handle and calls back with it.
// It refuses when the compositor has no such protocol or the window already
// has a handle out; `sender` is dropped then.
fn export_wayland_handle(gdk_window: &gtk::gdk::Window, sender: Sender<String>) {
    let sender = Box::into_raw(Box::new(sender));
    let asked = unsafe {
        gdk_wayland_sys::gdk_wayland_window_export_handle(
            wayland_window(gdk_window),
            Some(send_wayland_handle),
            sender.cast(),
            Some(drop_sender),
        )
    };
    if asked == glib::ffi::GFALSE {
        unsafe { drop_sender(sender.cast()) };
    }
}

// Called by GDK with the handle; `sender` is the one export_wayland_handle
// boxed, still owned by GDK.
unsafe extern "C" fn send_wayland_handle(
    _window: *mut gdk_wayland_sys::GdkWaylandWindow,
    handle: *const c_char,
    sender: *mut c_void,
) {
    let sender = &*sender.cast::<Sender<String>>();
    let handle = CStr::from_ptr(handle).to_string_lossy();
    let _ = sender.send(format!("wayland:{}", handle));
}

// Called by GDK when it is done with the sender, after the handle or without.
unsafe extern "C" fn drop_sender(sender: *mut c_void) {
    drop(Box::from_raw(sender.cast::<Sender<String>>()));
}
