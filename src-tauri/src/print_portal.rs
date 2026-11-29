// Printing through org.freedesktop.portal.Print: the desktop shows its own
// print dialog and sends the PDF to the printer picked there. The app needs
// no access to CUPS, so it works the same installed and inside a Flatpak.
// Without that portal, org.freedesktop.portal.OpenURI opens the PDF viewer.
use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PRINT_INTERFACE: &str = "org.freedesktop.portal.Print";
const OPEN_URI_INTERFACE: &str = "org.freedesktop.portal.OpenURI";
const REQUEST_INTERFACE: &str = "org.freedesktop.portal.Request";
const BUS_NAME: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";

// The longest a dialog of the portal is waited for. A dialog is the user's
// for as long as they keep it open, and a portal that goes away is noticed
// at once: this only ends the wait for one that stays and never answers,
// after a working day.
const RESPONSE_WAIT: Duration = Duration::from_secs(8 * 60 * 60);
// How often the wait looks at the clock and at the connection.
const WAIT_TICK: Duration = Duration::from_secs(1);

// How a dialog of the portal was closed.
#[derive(Debug, PartialEq)]
pub enum Dialog<Accepted> {
    Accepted(Accepted),
    Cancelled,
}

// What the print dialog was accepted with.
#[derive(Debug, PartialEq)]
pub struct PrintChoice {
    // Names the printer and the settings picked, for the Print that follows.
    token: u32,
    // The pages picked, when not all: the application sends only those. As
    // "0-2,4": counted from 0, both ends included.
    pub page_ranges: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    // The portal, or this interface of it, is not there: nothing was shown.
    Unavailable(String),
    // The portal was asked and could not do it, or went away before it
    // answered.
    Failed(String),
}

// The code of a Response signal: 0 when the request was carried out. The
// other codes are a cancel (1) and "ended some other way" (2).
const CARRIED_OUT: u32 = 0;
const CANCELLED: u32 = 1;

// Shows the print dialog. `parent` names the window it opens over, empty for
// none. Blocks until the dialog is closed: call it from a worker thread.
pub fn show_print_dialog(title: &str, parent: &str) -> Result<Dialog<PrintChoice>, Failure> {
    let portal = Portal::connect()?;
    let arguments = |handle_token: &str| prepare_arguments(parent, title, handle_token);
    let (code, results) = portal.request(PRINT_INTERFACE, "PreparePrint", None, arguments)?;
    // Older GTK portals answer 2, not 1, when the dialog is closed with
    // Escape: every close without an accept is a cancel.
    if code != CARRIED_OUT {
        return Ok(Dialog::Cancelled);
    }
    let choice = print_choice(&results)
        .ok_or_else(|| Failure::Failed("the print dialog gave no token".into()))?;
    Ok(Dialog::Accepted(choice))
}

// Prints `pdf` on the printer and with the settings of `choice`, without
// asking again. The KDE portal prints nothing without the token.
pub fn print(pdf: &Path, title: &str, parent: &str, choice: &PrintChoice) -> Result<(), Failure> {
    let portal = Portal::connect()?;
    let (descriptors, index) = descriptors_for(pdf).map_err(Failure::Failed)?;
    let arguments = print_arguments(parent, title, index, choice.token, &next_handle_token());
    // The Response to Print is not waited for, as GTK does not: the KDE
    // portal answers with a failure code when its print command succeeds.
    portal
        .call(PRINT_INTERFACE, "Print", Some(&descriptors), &arguments)
        .map_err(Failure::Failed)
}

// Opens `pdf` in the PDF viewer of the desktop and waits until the portal
// says whether it did. Cancelled is the "open with" dialog closed.
pub fn open_in_viewer(pdf: &Path, parent: &str) -> Result<Dialog<()>, Failure> {
    let portal = Portal::connect()?;
    let file = File::open(pdf).map_err(|e| Failure::Failed(e.to_string()))?;
    let descriptors = gio::UnixFDList::new();
    let index = descriptors
        .append(file.as_raw_fd())
        .map_err(|e| Failure::Failed(e.to_string()))?;
    let arguments = |handle_token: &str| open_file_arguments(parent, index, handle_token);
    let (code, _results) =
        portal.request(OPEN_URI_INTERFACE, "OpenFile", Some(&descriptors), arguments)?;
    viewer_outcome(code)
}

// What the code of the Response to OpenFile means. A cancel is the user
// closing the dialog that asks which program to use, or the one that says
// there is none: nothing more to tell them.
fn viewer_outcome(code: u32) -> Result<Dialog<()>, Failure> {
    match code {
        CARRIED_OUT => Ok(Dialog::Accepted(())),
        CANCELLED => Ok(Dialog::Cancelled),
        _ => Err(Failure::Failed("the desktop could not open the PDF".into())),
    }
}

// The files handed over with Print, and which of them is the document.
// xdg-desktop-portal-gtk closes file descriptor 0 when it removes the dialog
// of PreparePrint; in a portal with 0 free, the first file of a message that
// arrives before that gets that number and is closed with it. The document
// goes second, behind another handle to the same PDF.
fn descriptors_for(pdf: &Path) -> Result<(gio::UnixFDList, i32), String> {
    let descriptors = gio::UnixFDList::new();
    let mut index = 0;
    for _ in 0..2 {
        let file = File::open(pdf).map_err(|e| e.to_string())?;
        // The list keeps its own duplicate; `file` closes here.
        index = descriptors.append(file.as_raw_fd()).map_err(|e| e.to_string())?;
    }
    Ok((descriptors, index))
}

struct Portal {
    connection: gio::DBusConnection,
    // The longest the Response to a request is waited for.
    response_wait: Duration,
}

// What the wait for a request looks at: the Response, once it arrives, and
// whether the portal has left the bus since the request was made.
struct RequestWatch {
    response: Rc<RefCell<Option<(u32, glib::Variant)>>>,
    portal_left: Rc<Cell<bool>>,
    subscriptions: [gio::SignalSubscriptionId; 2],
}

impl Portal {
    fn connect() -> Result<Portal, Failure> {
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .map_err(|e| Failure::Unavailable(e.to_string()))?;
        Ok(Portal { connection, response_wait: RESPONSE_WAIT })
    }

    // A method that answers twice: at once, with the path of a request, and
    // when the request ends, with a Response signal on that path. Returns the
    // code and the results of that signal. `arguments` builds the method's
    // arguments around the token that names the request.
    fn request(
        &self,
        interface: &str,
        method: &str,
        descriptors: Option<&gio::UnixFDList>,
        arguments: impl Fn(&str) -> glib::Variant,
    ) -> Result<(u32, glib::Variant), Failure> {
        // The Response arrives in this context, on this thread.
        let context = glib::MainContext::new();
        context
            .with_thread_default(|| self.request_in(&context, interface, method, descriptors, arguments))
            .map_err(|e| Failure::Failed(e.to_string()))?
    }

    fn request_in(
        &self,
        context: &glib::MainContext,
        interface: &str,
        method: &str,
        descriptors: Option<&gio::UnixFDList>,
        arguments: impl Fn(&str) -> glib::Variant,
    ) -> Result<(u32, glib::Variant), Failure> {
        let handle_token = next_handle_token();
        let unique_name = self
            .connection
            .unique_name()
            .ok_or_else(|| Failure::Unavailable("not connected to the session bus".into()))?;
        let path = request_path(&unique_name, &handle_token);

        // Subscribed before the call, so a fast answer is not missed.
        let watch = self.watch_request(&path);
        let called = self.call(interface, method, descriptors, &arguments(&handle_token));
        let answered = match called {
            Ok(()) => self.wait_for_response(context, &watch),
            Err(reason) => Err(Failure::Unavailable(reason)),
        };
        for subscription in watch.subscriptions {
            self.connection.signal_unsubscribe(subscription);
        }
        if matches!(answered, Err(Failure::Failed(_))) {
            self.close_request(&path);
        }
        answered
    }

    // Tells the portal that a request is no longer waited for, so that it
    // takes its dialog away. No answer is expected, and a portal that is not
    // running is not started for this.
    fn close_request(&self, path: &str) {
        let message =
            gio::DBusMessage::new_method_call(Some(PORTAL_BUS), path, Some(REQUEST_INTERFACE), "Close");
        message.set_flags(
            gio::DBusMessageFlags::NO_REPLY_EXPECTED | gio::DBusMessageFlags::NO_AUTO_START,
        );
        let _ = self.connection.send_message(&message, gio::DBusSendMessageFlags::NONE);
        let _ = self.connection.flush_sync(gio::Cancellable::NONE);
    }

    fn watch_request(&self, path: &str) -> RequestWatch {
        let response = Rc::new(RefCell::new(None));
        let received = response.clone();
        let on_response = self.connection.signal_subscribe(
            Some(PORTAL_BUS),
            Some(REQUEST_INTERFACE),
            Some("Response"),
            Some(path),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, parameters| {
                *received.borrow_mut() = Some(response_of(parameters));
            },
        );
        let portal_left = Rc::new(Cell::new(false));
        let left = portal_left.clone();
        let on_owner_change = self.connection.signal_subscribe(
            Some(BUS_NAME),
            Some(BUS_NAME),
            Some("NameOwnerChanged"),
            Some(BUS_PATH),
            Some(PORTAL_BUS),
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, parameters| {
                if an_owner_left(parameters) {
                    left.set(true);
                }
            },
        );
        RequestWatch { response, portal_left, subscriptions: [on_response, on_owner_change] }
    }

    // Runs `context` until the request is answered. A request also ends, as
    // a failure, when the portal that took it leaves the bus, when the bus
    // connection closes, and when `response_wait` has passed: this returns
    // whatever the portal does.
    fn wait_for_response(
        &self,
        context: &glib::MainContext,
        watch: &RequestWatch,
    ) -> Result<(u32, glib::Variant), Failure> {
        // Wakes the loop so that the clock and the connection are looked at.
        let tick = glib::timeout_source_new(WAIT_TICK, None, glib::Priority::DEFAULT, || {
            glib::ControlFlow::Continue
        });
        tick.attach(Some(context));
        let deadline = Instant::now() + self.response_wait;
        let answered = loop {
            if let Some(response) = watch.response.borrow_mut().take() {
                break Ok(response);
            }
            if let Some(reason) = self.lost_request(watch, deadline) {
                break Err(Failure::Failed(reason.to_string()));
            }
            context.iteration(true);
        };
        tick.destroy();
        answered
    }

    // Why a request will get no Response any more, if so.
    fn lost_request(&self, watch: &RequestWatch, deadline: Instant) -> Option<&'static str> {
        if watch.portal_left.get() {
            return Some("the desktop portal went away before it answered");
        }
        if self.connection.is_closed() {
            return Some("the session bus closed before the desktop portal answered");
        }
        if Instant::now() >= deadline {
            return Some("the desktop portal did not answer");
        }
        None
    }

    // A method of the portal, with the files it hands over. A message rather
    // than call_with_unix_fd_list_sync: gio 0.18 panics there when the reply
    // carries no file descriptors.
    fn call(
        &self,
        interface: &str,
        method: &str,
        descriptors: Option<&gio::UnixFDList>,
        arguments: &glib::Variant,
    ) -> Result<(), String> {
        let message =
            gio::DBusMessage::new_method_call(Some(PORTAL_BUS), PORTAL_PATH, Some(interface), method);
        message.set_body(arguments);
        message.set_unix_fd_list(descriptors);
        let (reply, _serial) = self
            .connection
            .send_message_with_reply_sync(
                &message,
                gio::DBusSendMessageFlags::NONE,
                -1,
                gio::Cancellable::NONE,
            )
            .map_err(|e| e.to_string())?;
        accepted(&reply)
    }
}

// Whether a NameOwnerChanged signal, (name, old owner, new owner), tells of
// an owner that left the name or was replaced. A request dies with the portal
// that took it. A name that only gains an owner is a portal the bus started
// for this call.
fn an_owner_left(parameters: &glib::Variant) -> bool {
    if parameters.type_().as_str() != "(sss)" {
        return false;
    }
    let old_owner = parameters.child_value(1);
    old_owner.str().is_some_and(|owner| !owner.is_empty())
}

// The code and the results of a Response signal, (ua{sv}). A signal of any
// other shape counts as not carried out, so the wait for it still ends.
fn response_of(parameters: &glib::Variant) -> (u32, glib::Variant) {
    if parameters.type_().as_str() != "(ua{sv})" {
        return (2, empty_dictionary());
    }
    let code = parameters.child_value(0).get::<u32>().unwrap_or(2);
    (code, parameters.child_value(1))
}

// An error reply means the portal, or the interface asked, is not there.
fn accepted(reply: &gio::DBusMessage) -> Result<(), String> {
    if reply.message_type() != gio::DBusMessageType::Error {
        return Ok(());
    }
    let name = reply.error_name();
    Err(name.map_or_else(|| "D-Bus error".to_string(), |name| name.to_string()))
}

// The token and the page ranges in the results of PreparePrint.
fn print_choice(results: &glib::Variant) -> Option<PrintChoice> {
    let results = glib::VariantDict::new(Some(results));
    let token = results.lookup::<u32>("token").ok().flatten()?;
    let settings = results.lookup_value("settings", None);
    let page_ranges = settings.as_ref().and_then(page_ranges_for_the_application);
    Some(PrintChoice { token, page_ranges })
}

// The ranges of "print-pages: ranges". The portals print the whole file they
// are given: the GTK and GNOME ones through GTK, which leaves the range to
// the application, and the KDE one through lpr, without the range. With
// "all", and with "current" and "selection", which these dialogs do not
// offer here, the whole document prints.
fn page_ranges_for_the_application(settings: &glib::Variant) -> Option<String> {
    let dictionary = glib::VariantDict::new(Some(settings));
    let setting = |key: &str| dictionary.lookup::<String>(key).ok().flatten();
    if setting("print-pages").as_deref() != Some("ranges") {
        return None;
    }
    setting("page-ranges").filter(|ranges| !ranges.trim().is_empty())
}

// Each request gets its own token, which names its object path.
fn next_handle_token() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("eurooffice_{}_{}", std::process::id(), count)
}

// Where the portal answers a request: the caller's bus name without its
// colon and with underscores for dots, then the token.
fn request_path(unique_name: &str, handle_token: &str) -> String {
    let sender = unique_name.trim_start_matches(':').replace('.', "_");
    format!("{}/request/{}/{}", PORTAL_PATH, sender, handle_token)
}

fn empty_dictionary() -> glib::Variant {
    glib::VariantDict::new(None).end()
}

// (parent_window, title, settings, page_setup, options). The app only has a
// PDF to hand over, so that is the only format offered for printing to a file.
fn prepare_arguments(parent: &str, title: &str, handle_token: &str) -> glib::Variant {
    let options = glib::VariantDict::new(None);
    options.insert_value("handle_token", &handle_token.to_variant());
    options.insert_value("supported_output_file_formats", &vec!["pdf"].to_variant());
    glib::Variant::tuple_from_iter([
        parent.to_variant(),
        title.to_variant(),
        empty_dictionary(),
        empty_dictionary(),
        options.end(),
    ])
}

// (parent_window, title, fd, options).
fn print_arguments(
    parent: &str,
    title: &str,
    index: i32,
    print_token: u32,
    handle_token: &str,
) -> glib::Variant {
    let options = glib::VariantDict::new(None);
    options.insert_value("handle_token", &handle_token.to_variant());
    options.insert_value("token", &print_token.to_variant());
    glib::Variant::tuple_from_iter([
        parent.to_variant(),
        title.to_variant(),
        glib::variant::Handle(index).to_variant(),
        options.end(),
    ])
}

// (parent_window, fd, options). The viewer only reads the PDF, and the
// desktop opens its default one without asking which.
fn open_file_arguments(parent: &str, index: i32, handle_token: &str) -> glib::Variant {
    let options = glib::VariantDict::new(None);
    options.insert_value("handle_token", &handle_token.to_variant());
    options.insert_value("writable", &false.to_variant());
    options.insert_value("ask", &false.to_variant());
    glib::Variant::tuple_from_iter([
        parent.to_variant(),
        glib::variant::Handle(index).to_variant(),
        options.end(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(entries: &[(&str, &str)]) -> glib::Variant {
        let settings = glib::VariantDict::new(None);
        for (key, value) in entries {
            settings.insert_value(key, &value.to_variant());
        }
        settings.end()
    }

    // The settings a dialog was accepted with, as the results of PreparePrint.
    fn results(entries: &[(&str, &str)]) -> glib::Variant {
        let results = glib::VariantDict::new(None);
        results.insert_value("token", &7u32.to_variant());
        results.insert_value("settings", &settings(entries));
        results.end()
    }

    // Part of what xdg-desktop-portal-gtk 1.15.1 answers for "Pages: 2-3".
    const GTK_RANGE: &[(&str, &str)] = &[
        ("printer", "PDF"),
        ("print-pages", "ranges"),
        ("page-ranges", "1-2"),
        ("n-copies", "1"),
        ("collate", "false"),
        ("reverse", "false"),
    ];

    // What xdg-desktop-portal-kde 5.27.11 answers for "Pages from 2 to 3".
    const KDE_RANGE: &[(&str, &str)] = &[
        ("print-pages", "ranges"),
        ("page-ranges", "1-2"),
        ("n-copies", "1"),
        ("collate", "yes"),
        ("reverse", "no"),
        ("duplex", "simplex"),
        ("use-color", "yes"),
        ("resolution", "100"),
        ("number-up", "1"),
        ("number-up-layout", "lrtb"),
    ];

    // A session bus of its own for one test, which ends with it.
    struct TestBus {
        daemon: std::process::Child,
        address: String,
    }

    impl TestBus {
        // None where there is no dbus-daemon to start: the test is skipped.
        fn start() -> Option<TestBus> {
            use std::io::BufRead;
            let started = std::process::Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address"])
                .stdout(std::process::Stdio::piped())
                .spawn();
            let mut daemon = match started {
                Ok(daemon) => daemon,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    eprintln!("skipped: no dbus-daemon to start");
                    return None;
                }
                Err(error) => panic!("dbus-daemon did not start: {}", error),
            };
            let mut address = String::new();
            std::io::BufReader::new(daemon.stdout.take().unwrap())
                .read_line(&mut address)
                .unwrap();
            Some(TestBus { daemon, address: address.trim().to_string() })
        }

        fn connect(&self) -> gio::DBusConnection {
            let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
            gio::DBusConnection::for_address_sync(
                &self.address,
                flags,
                None,
                gio::Cancellable::NONE,
            )
            .unwrap()
        }

        // A portal on this bus that gives up on a request after `wait`.
        fn portal(&self, wait: Duration) -> Portal {
            Portal { connection: self.connect(), response_wait: wait }
        }
    }

    impl Drop for TestBus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    // What a fake portal was asked: a method, and the path of the request it
    // belongs to.
    type Asked = (String, String);

    // Takes the name of the portal on `bus` and answers each of its methods
    // with the path of a request, as the portal does, and nothing more: the
    // Response is up to the test. Every call is passed on to `asked`.
    fn fake_portal(bus: &TestBus, asked: std::sync::mpsc::Sender<Asked>) -> gio::DBusConnection {
        let portal = bus.connect();
        portal.add_filter(move |connection, message, incoming| {
            if !incoming || message.message_type() != gio::DBusMessageType::MethodCall {
                return Some(message.clone());
            }
            let Some(request) = request_of(message) else {
                return Some(message.clone());
            };
            let reply = message.new_method_reply();
            if request.0 != "Close" {
                let handle = glib::variant::ObjectPath::try_from(request.1.clone()).unwrap();
                reply.set_body(&glib::Variant::tuple_from_iter([handle.to_variant()]));
            }
            let _ = connection.send_message(&reply, gio::DBusSendMessageFlags::NONE);
            let _ = asked.send(request);
            None
        });
        let name = (PORTAL_BUS, 0u32).to_variant();
        portal
            .call_sync(
                Some(BUS_NAME),
                BUS_PATH,
                BUS_NAME,
                "RequestName",
                Some(&name),
                None,
                gio::DBusCallFlags::NONE,
                -1,
                gio::Cancellable::NONE,
            )
            .unwrap();
        portal
    }

    // The method of a call to the portal and the path of its request: the
    // path called, for Close, and the one the handle token names otherwise.
    fn request_of(call: &gio::DBusMessage) -> Option<Asked> {
        let method = call.member()?.to_string();
        let path = call.path()?.to_string();
        if method == "Close" {
            return Some((method, path));
        }
        if path != PORTAL_PATH {
            return None;
        }
        let body = call.body()?;
        let options = glib::VariantDict::new(Some(&body.child_value(body.n_children() - 1)));
        let handle_token = options.lookup::<String>("handle_token").ok().flatten()?;
        Some((method, request_path(&call.sender()?, &handle_token)))
    }

    // Asks `portal` for a print dialog on a thread of its own. The answer
    // comes through the channel once the request ends.
    fn request_a_dialog(
        portal: Portal,
    ) -> std::sync::mpsc::Receiver<Result<(u32, glib::Variant), Failure>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let arguments = |handle_token: &str| prepare_arguments("", "report.docx", handle_token);
            let _ = sender.send(portal.request(PRINT_INTERFACE, "PreparePrint", None, arguments));
        });
        receiver
    }

    // The reply the fake portal queued goes out first: closing drops what is
    // still queued.
    fn leave_the_bus(portal: &gio::DBusConnection) {
        portal.flush_sync(gio::Cancellable::NONE).unwrap();
        portal.close_sync(gio::Cancellable::NONE).unwrap();
    }

    // Long enough for a message to cross the test bus on a busy machine.
    const SOON: Duration = Duration::from_secs(10);

    #[test]
    fn a_request_ends_with_the_response_of_the_portal() {
        let Some(bus) = TestBus::start() else { return };
        let (asked_sender, asked) = std::sync::mpsc::channel();
        let fake = fake_portal(&bus, asked_sender);
        let answer = request_a_dialog(bus.portal(RESPONSE_WAIT));

        let (method, request) = asked.recv_timeout(SOON).unwrap();
        assert_eq!(method, "PreparePrint");
        let response = glib::Variant::tuple_from_iter([CANCELLED.to_variant(), empty_dictionary()]);
        fake.emit_signal(None, &request, REQUEST_INTERFACE, "Response", Some(&response)).unwrap();

        let (code, _results) = answer.recv_timeout(SOON).unwrap().unwrap();
        assert_eq!(code, CANCELLED);
    }

    #[test]
    fn a_request_ends_when_the_portal_leaves_the_bus() {
        let Some(bus) = TestBus::start() else { return };
        let (asked_sender, asked) = std::sync::mpsc::channel();
        let fake = fake_portal(&bus, asked_sender);
        let answer = request_a_dialog(bus.portal(RESPONSE_WAIT));

        asked.recv_timeout(SOON).unwrap();
        leave_the_bus(&fake);

        let ended = answer.recv_timeout(SOON).expect("the request never ended");
        assert!(matches!(ended, Err(Failure::Failed(_))), "{:?}", ended);
    }

    #[test]
    fn a_request_ends_when_the_portal_is_replaced() {
        let Some(bus) = TestBus::start() else { return };
        let (asked_sender, asked) = std::sync::mpsc::channel();
        let fake = fake_portal(&bus, asked_sender);
        let answer = request_a_dialog(bus.portal(RESPONSE_WAIT));

        asked.recv_timeout(SOON).unwrap();
        // A portal that restarts: the name gets its new owner at once.
        let (restarted_sender, _restarted_asked) = std::sync::mpsc::channel();
        let _restarted = fake_portal(&bus, restarted_sender);
        leave_the_bus(&fake);

        let ended = answer.recv_timeout(SOON).expect("the request never ended");
        assert!(matches!(ended, Err(Failure::Failed(_))), "{:?}", ended);
    }

    #[test]
    fn a_request_ends_when_the_portal_never_answers_and_closes_its_dialog() {
        let Some(bus) = TestBus::start() else { return };
        let (asked_sender, asked) = std::sync::mpsc::channel();
        let _fake = fake_portal(&bus, asked_sender);
        let answer = request_a_dialog(bus.portal(Duration::from_millis(300)));

        let (_method, request) = asked.recv_timeout(SOON).unwrap();
        let ended = answer.recv_timeout(SOON).expect("the request never ended");
        assert!(matches!(ended, Err(Failure::Failed(_))), "{:?}", ended);
        assert_eq!(asked.recv_timeout(SOON).unwrap(), ("Close".to_string(), request));
    }

    #[test]
    fn a_call_the_bus_cannot_deliver_is_a_portal_that_is_not_there() {
        let Some(bus) = TestBus::start() else { return };
        let answer = request_a_dialog(bus.portal(RESPONSE_WAIT));
        let ended = answer.recv_timeout(SOON).expect("the request never ended");
        assert!(matches!(ended, Err(Failure::Unavailable(_))), "{:?}", ended);
    }

    #[test]
    fn only_an_owner_that_leaves_ends_a_request() {
        let change = |old: &str, new: &str| (PORTAL_BUS, old, new).to_variant();
        assert!(an_owner_left(&change(":1.7", "")));
        assert!(an_owner_left(&change(":1.7", ":1.9")));
        // The bus starting the portal for the call that is waiting.
        assert!(!an_owner_left(&change("", ":1.9")));
        assert!(!an_owner_left(&"unexpected".to_variant()));
    }

    #[test]
    fn the_request_path_follows_the_portal_rule() {
        assert_eq!(
            request_path(":1.42", "eurooffice_7_0"),
            "/org/freedesktop/portal/desktop/request/1_42/eurooffice_7_0"
        );
    }

    #[test]
    fn handle_tokens_do_not_repeat() {
        assert_ne!(next_handle_token(), next_handle_token());
    }

    #[test]
    fn a_response_gives_its_code_and_results() {
        let signal = glib::Variant::tuple_from_iter([0u32.to_variant(), results(&[])]);
        let (code, results) = response_of(&signal);
        assert_eq!(code, CARRIED_OUT);
        let results = glib::VariantDict::new(Some(&results));
        assert_eq!(results.lookup::<u32>("token").unwrap(), Some(7));
    }

    #[test]
    fn a_response_of_another_shape_is_not_carried_out() {
        let (code, _) = response_of(&"unexpected".to_variant());
        assert_ne!(code, CARRIED_OUT);
        assert_ne!(code, CANCELLED);
    }

    #[test]
    fn the_choice_carries_the_token_of_the_dialog() {
        let choice = print_choice(&results(&[("printer", "PDF")])).unwrap();
        assert_eq!(choice.token, 7);
        assert_eq!(choice.page_ranges, None);
    }

    #[test]
    fn results_without_a_token_are_no_choice() {
        assert_eq!(print_choice(&empty_dictionary()), None);
    }

    #[test]
    fn the_ranges_of_the_gtk_dialog_are_for_the_application() {
        let choice = print_choice(&results(GTK_RANGE)).unwrap();
        assert_eq!(choice.page_ranges.as_deref(), Some("1-2"));
    }

    #[test]
    fn the_ranges_of_the_kde_dialog_are_for_the_application() {
        let choice = print_choice(&results(KDE_RANGE)).unwrap();
        assert_eq!(choice.page_ranges.as_deref(), Some("1-2"));
    }

    #[test]
    fn ranges_only_count_when_the_dialog_asked_for_ranges() {
        let all = [("printer", "PDF"), ("print-pages", "all"), ("page-ranges", "1-2")];
        assert_eq!(print_choice(&results(&all)).unwrap().page_ranges, None);
        let none = [("printer", "PDF"), ("print-pages", "ranges"), ("page-ranges", " ")];
        assert_eq!(print_choice(&results(&none)).unwrap().page_ranges, None);
        let missing = [("printer", "PDF"), ("print-pages", "ranges")];
        assert_eq!(print_choice(&results(&missing)).unwrap().page_ranges, None);
    }

    #[test]
    fn the_document_is_not_the_first_file_handed_over() {
        let pdf = std::env::temp_dir().join(format!("eo-print-portal-{}.pdf", std::process::id()));
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let (descriptors, index) = descriptors_for(&pdf).unwrap();
        std::fs::remove_file(&pdf).unwrap();
        assert_eq!(descriptors.length(), 2);
        assert_eq!(index, 1);
    }

    #[test]
    fn prepare_print_has_the_signature_of_the_portal() {
        let arguments = prepare_arguments("x11:2a", "report.docx", "eurooffice_7_0");
        assert_eq!(arguments.type_().as_str(), "(ssa{sv}a{sv}a{sv})");
        assert_eq!(arguments.child_value(0).str(), Some("x11:2a"));
        let options = glib::VariantDict::new(Some(&arguments.child_value(4)));
        assert_eq!(
            options.lookup::<Vec<String>>("supported_output_file_formats").unwrap(),
            Some(vec!["pdf".to_string()])
        );
    }

    #[test]
    fn print_carries_the_file_and_the_token_of_the_dialog() {
        let arguments = print_arguments("", "report.docx", 1, 99, "eurooffice_7_1");
        assert_eq!(arguments.type_().as_str(), "(ssha{sv})");
        let file = arguments.child_value(2).get::<glib::variant::Handle>();
        assert_eq!(file.map(|handle| handle.0), Some(1));
        let options = glib::VariantDict::new(Some(&arguments.child_value(3)));
        assert_eq!(options.lookup::<u32>("token").unwrap(), Some(99));
        assert_eq!(
            options.lookup::<String>("handle_token").unwrap(),
            Some("eurooffice_7_1".to_string())
        );
    }

    #[test]
    fn a_viewer_the_desktop_could_not_open_is_a_failure() {
        assert_eq!(viewer_outcome(0), Ok(Dialog::Accepted(())));
        assert_eq!(viewer_outcome(1), Ok(Dialog::Cancelled));
        assert!(matches!(viewer_outcome(2), Err(Failure::Failed(_))));
    }

    #[test]
    fn open_file_has_the_signature_of_the_portal() {
        let arguments = open_file_arguments("wayland:abc", 0, "eurooffice_7_2");
        assert_eq!(arguments.type_().as_str(), "(sha{sv})");
        assert_eq!(arguments.child_value(0).str(), Some("wayland:abc"));
        let options = glib::VariantDict::new(Some(&arguments.child_value(2)));
        assert_eq!(options.lookup::<bool>("writable").unwrap(), Some(false));
        assert_eq!(options.lookup::<bool>("ask").unwrap(), Some(false));
    }
}
