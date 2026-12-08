#!/usr/bin/env python3
"""Checks of fake_portal.py without the app, for selftest.sh:

    test_fake_portal.py OUT [--display :N]

Each check starts a bus from bus.conf and the fake portal on it. The print
checks speak to it as src-tauri/src/print_portal.rs does; with --display, the
file chooser checks open a GtkFileChooserNative with GTK_USE_PORTAL=1, as
rfd does, in a python3 of their own (GTK reads that variable once). Prints
"ok NAME" or "FAIL NAME: why" per check; exit status 1 when one failed.
"""
import os
import subprocess
import sys
import time

from gi.repository import Gio, GLib

HERE = os.path.dirname(os.path.abspath(__file__))
FAKE = os.path.join(HERE, "fake_portal.py")
BUS_CONF = os.path.join(HERE, "bus.conf")
BUS_NAME = "org.freedesktop.portal.Desktop"
PORTAL_PATH = "/org/freedesktop/portal/desktop"

# Long enough for a message to cross the bus on a busy runner.
SOON = 10

GTK_CLIENT = """
import sys
import gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk
actions = {"open": Gtk.FileChooserAction.OPEN, "save": Gtk.FileChooserAction.SAVE,
           "folder": Gtk.FileChooserAction.SELECT_FOLDER}
dialog = Gtk.FileChooserNative.new("Pick", None, actions[sys.argv[1]], None, None)
answer = dialog.run()
print(int(answer), dialog.get_filename() or "")
"""


class Failed(Exception):
    pass


def expect(condition, why):
    if not condition:
        raise Failed(why)


class Bus:
    """A bus from bus.conf and, once start_fake is called, the fake portal."""

    def __init__(self, out, name):
        self.dir = os.path.join(out, name)
        os.makedirs(self.dir, exist_ok=True)
        self.log = os.path.join(self.dir, "portal.log")
        started = subprocess.run(["dbus-daemon", "--config-file=" + BUS_CONF, "--fork",
                                  "--print-address=1", "--print-pid=1"],
                                 capture_output=True, text=True, check=True).stdout.split("\n")
        self.address, self.pid = started[0], int(started[1])
        self.env = dict(os.environ, DBUS_SESSION_BUS_ADDRESS=self.address)
        self.fakes = []

    def start_fake(self, *args):
        fake = subprocess.Popen([sys.executable, "-I", FAKE, self.log] + list(args), env=self.env,
                                stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        self.fakes.append(fake)
        return fake

    def wait_ready(self):
        deadline = time.monotonic() + SOON
        while time.monotonic() < deadline:
            if os.path.exists(self.log) and "ready " in self.read_log():
                return
            time.sleep(0.1)
        raise Failed("the fake portal never said ready")

    def read_log(self):
        with open(self.log, encoding="utf-8") as log:
            return log.read()

    def connect(self):
        return Gio.DBusConnection.new_for_address_sync(
            self.address,
            Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION,
            None, None)

    def close(self):
        for fake in self.fakes:
            fake.kill()
            fake.wait()
        os.kill(self.pid, 15)


class Caller:
    """A client of the portal: calls a method and waits for its Response,
    subscribed before the call, as the app does."""

    def __init__(self, connection):
        self.connection = connection
        self.context = GLib.MainContext.default()

    def request(self, interface, method, body, fds=None):
        responses = []
        subscription = self.connection.signal_subscribe(
            BUS_NAME, "org.freedesktop.portal.Request", "Response", None, None,
            Gio.DBusSignalFlags.NONE, lambda *signal: responses.append(signal[5].unpack()))
        message = Gio.DBusMessage.new_method_call(BUS_NAME, PORTAL_PATH, interface, method)
        message.set_body(body)
        if fds is not None:
            message.set_unix_fd_list(fds)
        started = time.monotonic()
        reply = self.connection.send_message_with_reply_sync(message, Gio.DBusSendMessageFlags.NONE,
                                                             SOON * 1000, None)[0]
        if reply.get_message_type() == Gio.DBusMessageType.ERROR:
            self.connection.signal_unsubscribe(subscription)
            return reply.get_error_name(), None, 0
        deadline = started + SOON
        while not responses and time.monotonic() < deadline:
            self.context.iteration(False)
            time.sleep(0.01)
        self.connection.signal_unsubscribe(subscription)
        expect(responses, "no Response to " + method)
        return None, responses[0], time.monotonic() - started


def options(token):
    return {"handle_token": GLib.Variant("s", token)}


def prepare_print(caller, token):
    body = GLib.Variant("(ssa{sv}a{sv}a{sv})", ("", "report.docx", {}, {}, options(token)))
    return caller.request("org.freedesktop.portal.Print", "PreparePrint", body)


# --- the checks -----------------------------------------------------------------------


def check_print_hands_over_the_pdf(out):
    """PreparePrint answers a token; Print copies the file of its handle, the
    second of two, as the app sends them."""
    bus = Bus(out, "print")
    try:
        printed = os.path.join(bus.dir, "printed.pdf")
        bus.start_fake("--respond", "file", "--printed", printed)
        bus.wait_ready()
        caller = Caller(bus.connect())
        _, (code, results), _ = prepare_print(caller, "t1")
        expect(code == 0, "PreparePrint answered {}".format(code))
        expect(results.get("token") == 7, "no token 7 in {}".format(results))
        pdf = os.path.join(bus.dir, "document.pdf")
        with open(pdf, "wb") as document:
            document.write(b"%PDF-1.4 the document\n")
        fds = Gio.UnixFDList.new()
        for _ in range(2):
            with open(pdf, "rb") as handle:
                fds.append(handle.fileno())
        body = GLib.Variant("(ssha{sv})", ("", "report.docx", 1, dict(options("t2"), token=GLib.Variant("u", 7))))
        error, _, _ = caller.request("org.freedesktop.portal.Print", "Print", body, fds)
        expect(error is None, "Print failed: {}".format(error))
        with open(printed, "rb") as copy:
            expect(copy.read() == b"%PDF-1.4 the document\n", "printed.pdf is not the document")
        expect("call Print.Print " in bus.read_log() and "token=7 bytes=22" in bus.read_log(), "no Print line")
    finally:
        bus.close()


def check_print_cancel(out):
    bus = Bus(out, "print-cancel")
    try:
        bus.start_fake("--respond", "cancel")
        bus.wait_ready()
        _, (code, _results), _ = prepare_print(Caller(bus.connect()), "t1")
        expect(code == 1, "a cancelled print dialog answered {}".format(code))
    finally:
        bus.close()


def check_delay(out):
    """The answer comes after --delay-ms, not before."""
    bus = Bus(out, "delay")
    try:
        bus.start_fake("--respond", "cancel", "--delay-ms", "800")
        bus.wait_ready()
        _, _, seconds = prepare_print(Caller(bus.connect()), "t1")
        expect(seconds >= 0.8, "answered after {:.2f} s".format(seconds))
    finally:
        bus.close()


def check_no_file_is_an_error(out):
    """--respond file without --file fails the call: it must not pass for
    the `empty` answer."""
    bus = Bus(out, "no-file")
    try:
        bus.start_fake("--respond", "file")
        bus.wait_ready()
        body = GLib.Variant("(ssa{sv})", ("", "Open", options("t1")))
        error, _, _ = Caller(bus.connect()).request("org.freedesktop.portal.FileChooser", "OpenFile", body)
        expect(error == "org.freedesktop.portal.Error.Failed", "answered {}".format(error))
    finally:
        bus.close()


def check_one_portal_per_bus(out):
    """A second fake on a bus that has one says so and exits 1."""
    bus = Bus(out, "two")
    try:
        bus.start_fake("--respond", "cancel")
        bus.wait_ready()
        second = bus.start_fake("--respond", "cancel")
        expect(second.wait(SOON) == 1, "the second fake did not exit 1")
        expect("name-lost " in bus.read_log(), "no name-lost line")
    finally:
        bus.close()


def check_bus_starts_nothing(out):
    """bus.conf has no service to start: any other name fails at once."""
    bus = Bus(out, "nothing")
    try:
        started = time.monotonic()
        try:
            bus.connect().call_sync("org.freedesktop.portal.Documents", "/org/freedesktop/portal/documents",
                                    "org.freedesktop.portal.Documents", "GetMountPoint", None, None,
                                    Gio.DBusCallFlags.NONE, SOON * 1000, None)
        except GLib.Error as error:
            expect("ServiceUnknown" in error.message, error.message)
            expect(time.monotonic() - started < 2, "the bus took its time to refuse")
            return
        raise Failed("a service answered")
    finally:
        bus.close()


GLIB_CLIENT = """
import time
from gi.repository import Gio, GLib
resolver = Gio.ProxyResolver.get_default()
monitor = Gio.NetworkMonitor.get_default()
# The monitor asks the portal with calls whose answers come through the loop.
deadline = time.monotonic() + 3
while monitor.get_connectivity() != Gio.NetworkConnectivity.FULL and time.monotonic() < deadline:
    GLib.MainContext.default().iteration(False)
    time.sleep(0.01)
print(type(resolver).__name__, type(monitor).__name__, ",".join(resolver.lookup("http://example.com/", None)),
      int(monitor.get_connectivity()), monitor.get_network_available())
"""


def check_glib_network(out):
    """With the variables of a portal case, GLib takes the proxy and the
    network from the portal (GLib 2.72 by GTK_USE_PORTAL, later ones by
    GIO_USE_PORTALS): no proxy, and a network that is up."""
    bus = Bus(out, "glib")
    try:
        bus.start_fake("--respond", "cancel")
        bus.wait_ready()
        env = dict(bus.env, GTK_USE_PORTAL="1", GIO_USE_PORTALS="1")
        done = subprocess.run([sys.executable, "-I", "-c", GLIB_CLIENT], env=env,
                              capture_output=True, text=True, timeout=SOON * 3)
        expect(done.returncode == 0, "the GLib client ended {}: {}".format(done.returncode, done.stderr[-300:]))
        resolver, monitor, proxies, connectivity, available = done.stdout.split()
        expect("Portal" in resolver and "Portal" in monitor, "GLib did not ask the portal: {} {}".format(resolver, monitor))
        expect(proxies == "direct://", "proxies " + proxies)
        expect(connectivity == "4" and available == "True", "network {} {}".format(connectivity, available))
    finally:
        bus.close()


def gtk_pick(bus, display, action):
    """What a GtkFileChooserNative answered: its response and file name."""
    env = dict(bus.env, DISPLAY=display, GDK_BACKEND="x11", GTK_USE_PORTAL="1")
    try:
        done = subprocess.run([sys.executable, "-I", "-c", GTK_CLIENT, action], env=env,
                              capture_output=True, text=True, timeout=SOON * 3)
    except subprocess.TimeoutExpired:
        raise Failed("GTK got no answer in {} s".format(SOON * 3))
    expect(done.returncode == 0, "the GTK client ended {}: {}".format(done.returncode, done.stderr[-300:]))
    answer, _, name = done.stdout.strip().partition(" ")
    return int(answer), name


# GTK_RESPONSE_ACCEPT and GTK_RESPONSE_CANCEL.
ACCEPT = -3
CANCEL = -6


def check_gtk(out, display, action, respond, want_answer, want_name):
    bus = Bus(out, "gtk-{}-{}".format(action, respond))
    try:
        picked = os.path.join(bus.dir, "picked.docx")
        bus.start_fake("--respond", respond, "--file", picked, "--delay-ms", "200")
        bus.wait_ready()
        answer, name = gtk_pick(bus, display, action)
        expect((answer, name) == (want_answer, want_name.replace("PICKED", picked)),
               "GTK answered {} {!r}".format(answer, name))
        method = "SaveFile" if action == "save" else "OpenFile"
        expect("call FileChooser." + method + " " in bus.read_log(), "the portal was not called")
        if action == "folder":
            expect("directory=True" in bus.read_log(), "GTK did not ask for a folder")
    finally:
        bus.close()


GTK_CHECKS = [
    ("GTK opens the file the portal picks", "open", "file", ACCEPT, "PICKED"),
    ("GTK saves to the file the portal picks", "save", "file", ACCEPT, "PICKED"),
    ("GTK takes success with an empty uris as accepted with no file (#85)", "save", "empty", ACCEPT, ""),
    ("GTK takes the cancel of the portal", "open", "cancel", CANCEL, ""),
    ("GTK asks the portal for a folder", "folder", "file", ACCEPT, "PICKED"),
]

CHECKS = [
    ("Print hands the portal the second of its two files", check_print_hands_over_the_pdf),
    ("a cancelled print dialog answers 1", check_print_cancel),
    ("the answer waits for --delay-ms", check_delay),
    ("--respond file without --file fails the call", check_no_file_is_an_error),
    ("a second fake portal on the bus exits 1", check_one_portal_per_bus),
    ("the bus of a case starts no service", check_bus_starts_nothing),
    ("GLib takes no proxy and a network that is up from the portal", check_glib_network),
]


def run(name, check, *args):
    try:
        check(*args)
    except (Failed, GLib.Error, subprocess.SubprocessError, OSError) as error:
        print("FAIL {}: {}".format(name, error))
        return False
    print("ok   {}".format(name))
    return True


def main(argv):
    out = argv[0]
    display = argv[2] if len(argv) > 2 and argv[1] == "--display" else ""
    results = [run(name, check, out) for name, check in CHECKS]
    if display:
        results += [run(name, check_gtk, out, display, *rest) for name, *rest in GTK_CHECKS]
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
