#!/usr/bin/env python3
"""A fake xdg-desktop-portal for the harness: it owns
org.freedesktop.portal.Desktop on the session bus it is started on and
answers the file chooser, the print dialog and OpenURI by itself, the way
the case asks: a file, no file, or a cancel, after a delay. It also says
there is no proxy and the network is up, as GLib asks the portal for both.

Every call and every answer is one line of LOG, which the harness reads to
know that the app asked the portal and what it was told.

    fake_portal.py LOG --respond file|empty|cancel [--file PATH]
                   [--delay-ms N] [--printed PATH]

--respond is what the file chooser answers: `file` (the URI of --file;
without one the call fails, rather than pass for `empty`),
`empty` (success with an empty `uris`, as the portal of a Flatpak without
its document portal does) or `cancel`. The print dialog is accepted unless
--respond is `cancel`; the PDF that Print hands over is copied to --printed.

Needs python3-gi only (GDBus). The name is asked with DO_NOT_QUEUE: when
another portal owns it the script says so in LOG and exits 1.
"""
import argparse
import os
import sys

from gi.repository import Gio, GLib

BUS_NAME = "org.freedesktop.portal.Desktop"
PORTAL_PATH = "/org/freedesktop/portal/desktop"
REQUEST_INTERFACE = "org.freedesktop.portal.Request"

# The interfaces as GTK, the print code of the app and the rule of request
# paths use them. The versions are those of xdg-desktop-portal 1.18: GTK asks
# FileChooser for 3 or more before it picks a folder through the portal.
INTROSPECTION = """
<node>
  <interface name="org.freedesktop.portal.FileChooser">
    <method name="OpenFile">
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="o" direction="out"/>
    </method>
    <method name="SaveFile">
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="o" direction="out"/>
    </method>
    <method name="SaveFiles">
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="o" direction="out"/>
    </method>
    <property name="version" type="u" access="read"/>
  </interface>
  <interface name="org.freedesktop.portal.Print">
    <method name="PreparePrint">
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="a{sv}" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="o" direction="out"/>
    </method>
    <method name="Print">
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="h" direction="in"/><arg type="a{sv}" direction="in"/>
      <arg type="o" direction="out"/>
    </method>
    <property name="version" type="u" access="read"/>
  </interface>
  <interface name="org.freedesktop.portal.OpenURI">
    <method name="OpenURI">
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="o" direction="out"/>
    </method>
    <method name="OpenFile">
      <arg type="s" direction="in"/><arg type="h" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="o" direction="out"/>
    </method>
    <property name="version" type="u" access="read"/>
  </interface>
  <interface name="org.freedesktop.portal.ProxyResolver">
    <method name="Lookup">
      <arg type="s" direction="in"/><arg type="as" direction="out"/>
    </method>
    <property name="version" type="u" access="read"/>
  </interface>
  <interface name="org.freedesktop.portal.NetworkMonitor">
    <method name="GetAvailable"><arg type="b" direction="out"/></method>
    <method name="GetMetered"><arg type="b" direction="out"/></method>
    <method name="GetConnectivity"><arg type="u" direction="out"/></method>
    <method name="GetStatus"><arg type="a{sv}" direction="out"/></method>
    <method name="CanReach">
      <arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="b" direction="out"/>
    </method>
    <signal name="changed"/>
    <property name="available" type="b" access="read"/>
    <property name="metered" type="b" access="read"/>
    <property name="connectivity" type="u" access="read"/>
    <property name="version" type="u" access="read"/>
  </interface>
</node>
"""

REQUEST_INTROSPECTION = """
<node>
  <interface name="org.freedesktop.portal.Request">
    <method name="Close"/>
  </interface>
</node>
"""

VERSIONS = {
    "org.freedesktop.portal.FileChooser": 4,
    "org.freedesktop.portal.Print": 3,
    "org.freedesktop.portal.OpenURI": 5,
    "org.freedesktop.portal.ProxyResolver": 1,
    "org.freedesktop.portal.NetworkMonitor": 3,
}

# GLib 2.72 (Ubuntu 22.04) also reads GTK_USE_PORTAL, and then takes the
# proxy and the state of the network from the portal: without them a
# connection, the remote inspector of WebKit included, fails. No proxy, and
# a network that is up: G_NETWORK_CONNECTIVITY_FULL is 4.
FULL_CONNECTIVITY = 4
NETWORK = {
    "available": GLib.Variant("b", True),
    "metered": GLib.Variant("b", False),
    "connectivity": GLib.Variant("u", FULL_CONNECTIVITY),
}

# The codes of a Response: carried out, and cancelled.
CARRIED_OUT = 0
CANCELLED = 1

# The token PreparePrint hands out, which Print must bring back.
PRINT_TOKEN = 7


def parse_args(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("log")
    parser.add_argument("--respond", choices=["file", "empty", "cancel"], default="file")
    parser.add_argument("--file", default="")
    parser.add_argument("--delay-ms", type=int, default=0)
    parser.add_argument("--printed", default="")
    return parser.parse_args(argv)


class Log:
    """One line per event, flushed at once: the harness reads it while it runs."""

    def __init__(self, path):
        self.out = open(path, "a", encoding="utf-8")

    def write(self, *words):
        self.out.write(" ".join(words) + "\n")
        self.out.flush()


def quoted(text):
    """A value on one line of the log."""
    return repr(text)


def request_path(sender, token):
    """The rule of the portal: the caller's name without ':' and with '_'
    for '.', then the token the caller gave."""
    return "{}/request/{}/{}".format(PORTAL_PATH, sender.lstrip(":").replace(".", "_"), token)


def option(options, key):
    value = options.get(key)
    return "" if value is None else value


def bytes_text(value):
    """current_folder and current_file are NUL-ended bytestrings (ay)."""
    if not value:
        return ""
    return bytes(value).rstrip(b"\0").decode("utf-8", "replace")


class FakePortal:
    def __init__(self, args, log):
        self.args = args
        self.log = log
        self.connection = None
        self.counter = 0
        self.request_info = Gio.DBusNodeInfo.new_for_xml(REQUEST_INTROSPECTION).interfaces[0]

    # --- requests ---------------------------------------------------------------

    def new_request(self, sender, options):
        """Exports the Request object of a call and gives its path."""
        self.counter += 1
        token = option(options, "handle_token") or "fake{}".format(self.counter)
        path = request_path(sender, token)
        registration = self.connection.register_object(path, self.request_info, self.on_request_call, None, None)
        return path, registration

    def on_request_call(self, connection, sender, path, interface, method, parameters, invocation):
        self.log.write("close", "path=" + path)
        invocation.return_value(None)

    def respond_later(self, sender, request, code, results, what):
        """The Response goes to the caller alone: GTK subscribes to it
        without a match rule, so a broadcast would never reach it."""
        path, registration = request

        def respond():
            self.connection.emit_signal(sender, path, REQUEST_INTERFACE, "Response",
                                        GLib.Variant("(ua{sv})", (code, results)))
            self.connection.unregister_object(registration)
            self.log.write("response", what, "code={}".format(code), describe(results))
            return GLib.SOURCE_REMOVE

        GLib.timeout_add(max(self.args.delay_ms, 0), respond)

    # --- the methods ------------------------------------------------------------

    def on_call(self, connection, sender, path, interface, method, parameters, invocation):
        name = interface.rsplit(".", 1)[-1] + "." + method
        handler = HANDLERS.get(name)
        if handler is None:
            invocation.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", name)
            return
        handler(self, name, sender, parameters, invocation)

    def file_chooser(self, name, sender, parameters, invocation):
        parent, title, options = parameters.unpack()
        self.log.write("call", name, "sender=" + sender, "parent=" + quoted(parent), "title=" + quoted(title),
                       "current_name=" + quoted(option(options, "current_name")),
                       "current_folder=" + quoted(bytes_text(option(options, "current_folder"))),
                       "directory=" + str(bool(option(options, "directory"))))
        if self.args.respond == "file" and not self.args.file:
            # Answering with no file would pass for the `empty` answer.
            self.log.write("error", name, "no --file to answer with")
            invocation.return_dbus_error("org.freedesktop.portal.Error.Failed", "the fake portal has no file")
            return
        request = self.new_request(sender, options)
        invocation.return_value(GLib.Variant("(o)", (request[0],)))
        code, results = self.file_answer()
        self.respond_later(sender, request, code, results, name)

    def file_answer(self):
        """The code and results of the file chooser. `uris` is always there:
        GTK 3.24 reads it uninitialised when it is missing, even on a cancel."""
        uris = []
        if self.args.respond == "file":
            uris = [Gio.File.new_for_path(os.path.abspath(self.args.file)).get_uri()]
        code = CANCELLED if self.args.respond == "cancel" else CARRIED_OUT
        results = {"uris": GLib.Variant("as", uris)}
        return code, results

    def prepare_print(self, name, sender, parameters, invocation):
        parent, title, _settings, _setup, options = parameters.unpack()
        self.log.write("call", name, "sender=" + sender, "parent=" + quoted(parent), "title=" + quoted(title))
        request = self.new_request(sender, options)
        invocation.return_value(GLib.Variant("(o)", (request[0],)))
        if self.args.respond == "cancel":
            self.respond_later(sender, request, CANCELLED, {}, name)
            return
        results = {
            "settings": GLib.Variant("a{sv}", {"printer": GLib.Variant("s", "fake"),
                                               "print-pages": GLib.Variant("s", "all")}),
            "page-setup": GLib.Variant("a{sv}", {}),
            "token": GLib.Variant("u", PRINT_TOKEN),
        }
        self.respond_later(sender, request, CARRIED_OUT, results, name)

    def print_file(self, name, sender, parameters, invocation):
        parent, title, index, options = parameters.unpack()
        size = self.copy_handed_file(invocation, index, self.args.printed)
        token = option(options, "token")
        self.log.write("call", name, "sender=" + sender, "title=" + quoted(title),
                       "token={}".format(token), "bytes={}".format(size))
        request = self.new_request(sender, options)
        invocation.return_value(GLib.Variant("(o)", (request[0],)))
        self.respond_later(sender, request, CARRIED_OUT, {}, name)

    def open_uri(self, name, sender, parameters, invocation):
        options = parameters.unpack()[-1]
        self.log.write("call", name, "sender=" + sender)
        request = self.new_request(sender, options)
        invocation.return_value(GLib.Variant("(o)", (request[0],)))
        self.respond_later(sender, request, CARRIED_OUT, {}, name)

    def copy_handed_file(self, invocation, index, target):
        """Copies the file the caller handed over as handle INDEX to TARGET
        and gives its size, or -1 when there is no such file."""
        fds = invocation.get_message().get_unix_fd_list()
        if fds is None or index >= fds.get_length():
            return -1
        fd = fds.get(index)
        with os.fdopen(fd, "rb") as handed:
            data = handed.read()
        if target:
            with open(target, "wb") as out:
                out.write(data)
        return len(data)

    def proxy_lookup(self, name, sender, parameters, invocation):
        invocation.return_value(GLib.Variant("(as)", (["direct://"],)))

    def network(self, name, sender, parameters, invocation):
        """The network is up, not metered, and reaches every host."""
        answers = {
            "NetworkMonitor.GetAvailable": GLib.Variant("(b)", (True,)),
            "NetworkMonitor.GetMetered": GLib.Variant("(b)", (False,)),
            "NetworkMonitor.GetConnectivity": GLib.Variant("(u)", (FULL_CONNECTIVITY,)),
            "NetworkMonitor.GetStatus": GLib.Variant("(a{sv})", (NETWORK,)),
            "NetworkMonitor.CanReach": GLib.Variant("(b)", (True,)),
        }
        invocation.return_value(answers[name])

    def get_property(self, connection, sender, path, interface, name):
        if name == "version":
            return GLib.Variant("u", VERSIONS[interface])
        return NETWORK[name]

    # --- the bus ----------------------------------------------------------------

    def on_bus(self, connection, name):
        self.connection = connection
        for interface in Gio.DBusNodeInfo.new_for_xml(INTROSPECTION).interfaces:
            connection.register_object(PORTAL_PATH, interface, self.on_call, self.get_property, None)

    def on_name(self, connection, name):
        self.log.write("ready", "name=" + name, "respond=" + self.args.respond,
                       "delay_ms={}".format(self.args.delay_ms))

    def on_name_lost(self, connection, name):
        """Another portal has the name, or there is no bus: nothing to fake.
        An exception in a GLib callback would not end the loop."""
        self.log.write("name-lost", "name=" + name)
        os._exit(1)


HANDLERS = {
    "FileChooser.OpenFile": FakePortal.file_chooser,
    "FileChooser.SaveFile": FakePortal.file_chooser,
    "FileChooser.SaveFiles": FakePortal.file_chooser,
    "Print.PreparePrint": FakePortal.prepare_print,
    "Print.Print": FakePortal.print_file,
    "OpenURI.OpenURI": FakePortal.open_uri,
    "OpenURI.OpenFile": FakePortal.open_uri,
    "ProxyResolver.Lookup": FakePortal.proxy_lookup,
    "NetworkMonitor.GetAvailable": FakePortal.network,
    "NetworkMonitor.GetMetered": FakePortal.network,
    "NetworkMonitor.GetConnectivity": FakePortal.network,
    "NetworkMonitor.GetStatus": FakePortal.network,
    "NetworkMonitor.CanReach": FakePortal.network,
}


def describe(results):
    """The results of a Response in one word: its uris, or its keys."""
    uris = results.get("uris")
    if uris is not None:
        return "uris=" + ",".join(uris.unpack())
    return "keys=" + ",".join(sorted(results))


def main(argv):
    args = parse_args(argv)
    log = Log(args.log)
    portal = FakePortal(args, log)
    Gio.bus_own_name(Gio.BusType.SESSION, BUS_NAME, Gio.BusNameOwnerFlags.DO_NOT_QUEUE,
                     portal.on_bus, portal.on_name, portal.on_name_lost)
    GLib.MainLoop().run()


if __name__ == "__main__":
    main(sys.argv[1:])
